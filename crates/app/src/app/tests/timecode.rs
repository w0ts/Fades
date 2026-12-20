//! Timecode control in the app: the settings reach the engine as one
//! decoder per deck, built off the UI thread; a new engine gets new ones;
//! Live Input and timecode exclude each other; the record is detected from
//! the input; the mode cycles from the header's button and the mapping.

use std::time::{Duration, Instant};

use fades_control::{Action, Trigger};
use fades_engine::Command;
use fades_engine::input::InputFeed;
use fades_engine::timecode::{Format, Generator};

use super::Harness;
use crate::features::Feature;
use crate::timecode::Mode;

/// Polls the timecode decks until `found` matches a command they sent;
/// the commands sent meanwhile.
fn poll_until(h: &mut Harness, what: &str, found: impl Fn(&Command) -> bool) -> Vec<Command> {
    let start = Instant::now();
    let mut sent = Vec::new();
    loop {
        let state = h.app.engine_state();
        h.app.outbox.clear();
        h.app.poll_timecode(&state);
        sent.append(&mut h.app.outbox);
        if sent.iter().any(&found) {
            return sent;
        }
        assert!(
            start.elapsed() < Duration::from_secs(60),
            "timed out: {what}"
        );
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn polled(h: &mut Harness) -> Vec<Command> {
    let state = h.app.engine_state();
    h.app.outbox.clear();
    h.app.poll_timecode(&state);
    std::mem::take(&mut h.app.outbox)
}

fn decoders(sent: &[Command], deck: usize) -> usize {
    sent.iter()
        .filter(|c| matches!(c, Command::Timecode(d, Some(_)) if *d == deck))
        .count()
}

fn timecode_on(name: &str, deck: usize) -> Harness {
    let mut h = Harness::new(name);
    h.app.settings.input_routing.decks[deck] = Some((0, 1));
    h.app.settings.timecode.decks[deck].on = true;
    h.app.settings.timecode.decks[deck].record = "traktor_a".into();
    h
}

#[test]
fn turning_a_deck_to_timecode_sends_one_decoder_and_the_engine_runs_it() {
    let mut h = timecode_on("timecode on", 1);
    let sent = poll_until(&mut h, "the decoder", |c| {
        matches!(c, Command::Timecode(1, Some(_)))
    });
    assert_eq!(decoders(&sent, 1), 1);
    for _ in 0..20 {
        assert_eq!(decoders(&polled(&mut h), 1), 0, "sent once");
    }
    for c in sent {
        h.app.outbox.push(c);
    }
    h.until_engine("the engine's timecode deck", |s| {
        s.timecode[1].is_some_and(|t| t.format == Some(Format::TraktorA))
    });
    assert!(h.app.decks[1].timecode.is_some(), "the header shows it");
    // Off: the engine lets it go.
    h.app.settings.timecode.decks[1].on = false;
    let sent = polled(&mut h);
    assert!(sent.iter().any(|c| matches!(c, Command::Timecode(1, None))));
    assert!(h.app.decks[1].timecode.is_none());
}

#[test]
fn a_new_engine_or_another_record_gets_a_new_decoder() {
    let mut h = timecode_on("timecode reopen", 0);
    poll_until(&mut h, "the first", |c| {
        matches!(c, Command::Timecode(0, Some(_)))
    });
    // The audio restarted (`restart_audio`).
    h.app.timecode.forget();
    poll_until(&mut h, "after the restart", |c| {
        matches!(c, Command::Timecode(0, Some(_)))
    });
    h.app.settings.timecode.decks[0].record = "serato_2a".into();
    let sent = poll_until(&mut h, "the new record", |c| {
        matches!(c, Command::Timecode(0, Some(_)))
    });
    let format = sent.iter().find_map(|c| match c {
        Command::Timecode(0, Some(t)) => Some(t.state().format),
        _ => None,
    });
    assert_eq!(format, Some(Some(Format::Serato2A)));
}

#[test]
fn no_decoder_without_the_feature_or_an_input_pair() {
    let mut h = timecode_on("timecode needs", 2);
    h.app.settings.features = h.app.settings.features.with(Feature::Timecode, false);
    std::thread::sleep(Duration::from_millis(50));
    assert_eq!(decoders(&polled(&mut h), 2), 0);
    h.app.settings.features = h.app.settings.features.with(Feature::Timecode, true);
    h.app.settings.input_routing.decks[2] = None;
    std::thread::sleep(Duration::from_millis(50));
    assert_eq!(decoders(&polled(&mut h), 2), 0);
}

#[test]
fn live_input_and_timecode_exclude_each_other() {
    let mut h = timecode_on("timecode live", 1);
    poll_until(&mut h, "the decoder", |c| {
        matches!(c, Command::Timecode(1, Some(_)))
    });
    let state = h.app.engine_state();
    h.app.set_live(1, true, &state);
    assert!(h.app.decks[1].live);
    assert!(!h.app.settings.timecode.decks[1].on, "timecode went off");
    let sent = polled(&mut h);
    assert!(sent.iter().any(|c| matches!(c, Command::Timecode(1, None))));
    // Back: timecode on turns Live Input off.
    h.app.set_timecode(1, true, &state);
    assert!(!h.app.decks[1].live, "Live Input went off");
    poll_until(&mut h, "the decoder again", |c| {
        matches!(c, Command::Timecode(1, Some(_)))
    });
}

#[test]
fn the_mode_cycles_from_the_mapping_and_reaches_the_engine() {
    let mut h = timecode_on("timecode mode", 0);
    poll_until(&mut h, "the decoder", |c| {
        matches!(c, Command::Timecode(0, Some(_)))
    });
    let state = h.app.engine_state();
    h.app
        .execute(Action::TimecodeMode { deck: 0 }, Trigger::Press, &state);
    assert_eq!(h.app.settings.timecode.decks[0].mode, Mode::Internal);
    let sent = polled(&mut h);
    let mode = sent.iter().find_map(|c| match c {
        Command::TimecodeSettings(0, s) => Some(s.mode),
        _ => None,
    });
    assert_eq!(mode, Some(fades_engine::timecode::Mode::Internal));
    h.app
        .execute(Action::TimecodeMode { deck: 0 }, Trigger::Set(0.1), &state);
    assert_eq!(h.app.settings.timecode.decks[0].mode, Mode::Absolute);
    h.app
        .execute(Action::TimecodeOn { deck: 0 }, Trigger::Press, &state);
    assert!(!h.app.settings.timecode.decks[0].on);
}

#[test]
fn old_settings_files_load_with_timecode_off() {
    let old: crate::prefs::Settings =
        serde_json::from_str(r#"{"wave_zoom_s": 8.0}"#).expect("an old file reads");
    assert!(old.timecode.decks.iter().all(|d| !d.on));
    let broken: crate::prefs::Settings =
        serde_json::from_str(r#"{"timecode": {"decks": [{"on": true, "mode": 7}]}}"#)
            .expect("a broken field reads");
    assert!(broken.timecode.decks[0].on);
    assert_eq!(broken.timecode.decks[0].mode, Mode::Relative);
}

/// Frames the harness renders per frame (`Harness::frame`).
const FRAMES: usize = 512;

#[test]
fn the_record_is_detected_from_the_input_and_read() {
    let mut h = Harness::new("timecode detect");
    let (mut producer, consumer) = rtrb::RingBuffer::<f32>::new(FRAMES * 2 * 16);
    h.renderer
        .set_input(Some(InputFeed::new(consumer, 2, 4096)));
    h.app.settings.input_routing.decks[0] = Some((0, 1));
    h.app.settings.timecode.decks[0].on = true;
    let format = Format::Serato2A;
    let def = format.definition();
    let generator = Generator::new(format, 0, def.length - 1);
    let start = Instant::now();
    let mut at = 0usize;
    let mut play = || {
        for _ in 0..FRAMES {
            let position = 1000.0 + at as f64 * f64::from(def.resolution) / 44_100.0;
            let (l, r) = generator.frame(position);
            at += 1;
            let _ = producer.push(l);
            let _ = producer.push(r);
        }
    };
    while h.app.settings.timecode.decks[0].detected != def.name {
        assert!(
            start.elapsed() < Duration::from_secs(120),
            "timed out: the record detected"
        );
        play();
        h.frame();
    }
    assert!(!h.app.settings.timecode.decks[0].detected_45);
    h.until_engine("the detected record's decoder", |s| {
        s.timecode[0].is_some_and(|t| t.format == Some(format))
    });
    assert!(
        h.app.timecode.deck_monitor(0).points.len() > 100,
        "the scope fills"
    );
    // The DVS page names the record too while it is read.
    h.app.settings.compact_hub = true;
    h.app.prefs.show_page(crate::prefs::Page::Dvs);
    let name = format!("{} (detected)", crate::timecode::record_label(def.name));
    let whole = eframe::egui::Rect::from_min_size(eframe::egui::Pos2::ZERO, h.screen);
    let mut named = false;
    for _ in 0..50 {
        play();
        let shapes = super::cues::frame_with(&mut h, Vec::new());
        named |= !super::cues::text_at(&shapes, &name, whole).is_empty();
    }
    assert!(named, "the page says {name}");
}

#[test]
fn a_record_the_first_guess_locks_onto_is_still_detected() {
    // Traktor A at 45 rpm: the first guess (Traktor A at 33) locks onto it
    // at 1.35 times the speed. Detection must still name the speed.
    let mut h = Harness::new("timecode detect 45");
    let (mut producer, consumer) = rtrb::RingBuffer::<f32>::new(FRAMES * 2 * 16);
    h.renderer
        .set_input(Some(InputFeed::new(consumer, 2, 4096)));
    h.app.settings.input_routing.decks[0] = Some((0, 1));
    h.app.settings.timecode.decks[0].on = true;
    let format = Format::TraktorA;
    let def = format.definition();
    let generator = Generator::new(format, 0, def.length - 1);
    let step = f64::from(def.resolution) * fades_engine::timecode::SPEED_45 / 44_100.0;
    let start = Instant::now();
    let mut at = 0usize;
    let mut locked = false;
    while !h.app.settings.timecode.decks[0].detected_45 {
        assert!(
            start.elapsed() < Duration::from_secs(60),
            "timed out: the speed detected (the first guess locked: {locked})"
        );
        for _ in 0..FRAMES {
            let (l, r) = generator.frame(1000.0 + at as f64 * step);
            at += 1;
            let _ = producer.push(l);
            let _ = producer.push(r);
        }
        h.frame();
        locked |= h.app.engine_state().timecode[0]
            .is_some_and(|t| t.signal == fades_engine::timecode::Signal::Ok);
    }
    assert_eq!(h.app.settings.timecode.decks[0].detected, def.name);
}

#[test]
fn the_deck_s_mode_is_saved_and_every_new_decoder_takes_it() {
    // Only the User changes the mode: a restart of the audio, another
    // record and a restart of the app keep the one chosen.
    let mut h = timecode_on("timecode mode kept", 1);
    h.app.settings.timecode.decks[1].mode = Mode::Absolute;
    let absolute = |sent: &[Command]| {
        sent.iter().any(|c| {
            matches!(c, Command::Timecode(1, Some(t))
                if t.settings().mode == fades_engine::timecode::Mode::Absolute)
        })
    };
    let sent = poll_until(&mut h, "the first", |c| {
        matches!(c, Command::Timecode(1, Some(_)))
    });
    assert!(absolute(&sent));
    h.app.timecode.forget();
    let sent = poll_until(&mut h, "after the restart", |c| {
        matches!(c, Command::Timecode(1, Some(_)))
    });
    assert!(absolute(&sent));
    h.app.settings.timecode.decks[1].record = "serato_2a".into();
    let sent = poll_until(&mut h, "the new record", |c| {
        matches!(c, Command::Timecode(1, Some(_)))
    });
    assert!(absolute(&sent));
    let saved = serde_json::to_string(&h.app.settings).expect("the settings save");
    let loaded: crate::prefs::Settings = serde_json::from_str(&saved).expect("and load");
    assert_eq!(loaded.timecode.decks[1].mode, Mode::Absolute);
    assert_eq!(loaded.timecode.decks[0].mode, Mode::Relative, "per deck");
}

#[test]
fn the_needle_drop_setting_is_one_for_every_deck_and_saved() {
    use crate::timecode::NeedleDrop;
    let mut h = timecode_on("timecode needle drop", 0);
    assert_eq!(h.app.settings.timecode.needle_drop, NeedleDrop::Adaptive);
    poll_until(&mut h, "the decoder", |c| {
        matches!(c, Command::Timecode(0, Some(t))
            if t.settings().needle == fades_engine::timecode::NeedleMap::Adaptive)
    });
    // Deck 2's panel sets it (as its row does): every deck takes it.
    h.app.feed_dvs_views();
    let shown = h.app.decks[0].dvs.as_ref().map(|s| s.deck.needle_drop);
    assert_eq!(shown, Some(NeedleDrop::Adaptive));
    let mut deck = h.app.settings.timecode.decks[1].clone();
    deck.needle_drop = NeedleDrop::Exact;
    h.app.apply_dvs_setup(1, (deck, None));
    assert_eq!(h.app.settings.timecode.needle_drop, NeedleDrop::Exact);
    assert_eq!(
        h.app.settings.timecode.decks[1].needle_drop,
        NeedleDrop::Adaptive,
        "not kept per deck"
    );
    let sent = polled(&mut h);
    assert!(
        sent.iter()
            .any(|c| matches!(c, Command::TimecodeSettings(0, s)
            if s.needle == fades_engine::timecode::NeedleMap::Exact)),
        "every deck's engine settings: {sent:?}"
    );
    // Saved, and read back; old files and a broken value read as adaptive.
    let saved = serde_json::to_string(&h.app.settings).expect("the settings save");
    let loaded: crate::prefs::Settings = serde_json::from_str(&saved).expect("and load");
    assert_eq!(loaded.timecode.needle_drop, NeedleDrop::Exact);
    let old: crate::prefs::Settings =
        serde_json::from_str(r#"{"timecode": {"decks": [{"on": true}]}}"#).expect("old");
    assert_eq!(old.timecode.needle_drop, NeedleDrop::Adaptive);
    assert!(old.timecode.decks[0].on);
    // The setting's earlier names.
    for (name, now) in [
        ("Time", NeedleDrop::Exact),
        ("WholeTrack", NeedleDrop::Adaptive),
    ] {
        let text = format!(r#"{{"timecode": {{"needle_drop": "{name}"}}}}"#);
        let earlier: crate::prefs::Settings = serde_json::from_str(&text).expect("earlier");
        assert_eq!(earlier.timecode.needle_drop, now, "{name}");
    }
    let broken: crate::prefs::Settings =
        serde_json::from_str(r#"{"timecode": {"decks": [{"on": true}], "needle_drop": 3}}"#)
            .expect("broken");
    assert_eq!(broken.timecode.needle_drop, NeedleDrop::Adaptive);
    assert!(broken.timecode.decks[0].on);
}

/// Needle Lifted is one setting for every DVS deck: deck 2's panel changes
/// it for decks 1 to 4 (their panels and their engine settings). Earlier
/// files kept it per deck: the first DVS deck's value is taken, and the
/// per-deck values are no longer written.
#[test]
fn the_needle_lifted_setting_is_one_for_every_deck_and_old_files_load() {
    use crate::status::DeckType;
    use crate::timecode::Lost;
    use fades_engine::DECKS;
    use fades_engine::timecode::LostSignal;
    let mut h = Harness::new("timecode needle lifted");
    h.app.apply_deck_types([Some(DeckType::Timecode); DECKS]);
    for d in 0..DECKS {
        h.app.settings.input_routing.decks[d] = Some((0, 1));
        h.app.settings.timecode.decks[d].record = "traktor_a".into();
    }
    let mut sent = Vec::new();
    for d in 0..DECKS {
        if decoders(&sent, d) == 0 {
            sent.append(&mut poll_until(
                &mut h,
                "every deck's decoder",
                |c| matches!(c, Command::Timecode(x, Some(_)) if *x == d),
            ));
        }
    }
    assert_eq!(h.app.settings.timecode.lost, Lost::Stop, "the default");
    h.app.settings.timecode.lost = Lost::Continue;
    polled(&mut h);
    // Deck 2's panel sets it (as its row does).
    h.app.feed_dvs_views();
    let mut deck = h.app.decks[1]
        .dvs
        .as_ref()
        .expect("deck 2's panel")
        .deck
        .clone();
    deck.lost = Lost::Stop;
    h.app.apply_dvs_setup(1, (deck, Some((0, 1))));
    assert_eq!(h.app.settings.timecode.lost, Lost::Stop);
    let sent = polled(&mut h);
    for d in 0..DECKS {
        assert!(
            sent.iter()
                .any(|c| matches!(c, Command::TimecodeSettings(x, s)
                if *x == d && s.lost == LostSignal::Stop)),
            "deck {}'s engine settings: {sent:?}",
            d + 1
        );
        let shown = h.app.decks[d].dvs.as_ref().map(|s| s.deck.lost);
        assert_eq!(shown, Some(Lost::Stop), "deck {}'s panel", d + 1);
        assert_eq!(h.app.settings.timecode.decks[d].lost, Lost::default());
    }
    // Saved once, globally; no deck carries it in the file.
    let saved = serde_json::to_value(&h.app.settings).expect("the settings save");
    assert_eq!(saved["timecode"]["lost"], "Stop");
    for d in 0..DECKS {
        assert!(saved["timecode"]["decks"][d].get("lost").is_none());
    }
    let (loaded, rejected) = crate::prefs::Settings::from_json(&saved.to_string());
    assert!(rejected.is_empty(), "{rejected:?}");
    assert_eq!(loaded.timecode.lost, Lost::Stop);
    // An earlier file with a different value on each deck: the first DVS
    // deck's (deck 2) is taken over the default, nothing is rejected.
    let (old, rejected) = crate::prefs::Settings::from_json(
        r#"{"timecode": {"decks": [
            {"on": false, "lost": "Stop"},
            {"on": true, "lost": "Continue", "phono": true},
            {"on": true, "lost": "Stop"},
            {"on": true, "lost": "Explode"}
        ]}}"#,
    );
    assert!(rejected.is_empty(), "{rejected:?}");
    assert_eq!(old.timecode.lost, Lost::Continue);
    assert!(old.timecode.decks[1].on && old.timecode.decks[1].phono);
    assert!(old.timecode.decks.iter().all(|d| d.lost == Lost::default()));
    // No DVS deck: the default.
    let (none, _) = crate::prefs::Settings::from_json(
        r#"{"timecode": {"decks": [{"on": false, "lost": "Continue"}]}}"#,
    );
    assert_eq!(none.timecode.lost, Lost::Stop);
}

/// A record playing into the harness's input, frame by frame.
struct Record {
    generator: Generator,
    /// Cycles per input frame.
    step: f64,
    at: f64,
}

impl Record {
    fn new(format: Format, speed: f64, from: f64) -> Self {
        let def = format.definition();
        Record {
            generator: Generator::new(format, 0, def.length - 1),
            step: f64::from(def.resolution) * speed / 44_100.0,
            at: from,
        }
    }

    /// One frame of the harness with the record's signal on its input.
    fn frame(&mut self, h: &mut Harness, producer: &mut rtrb::Producer<f32>) {
        for _ in 0..FRAMES {
            let (l, r) = self.generator.frame(self.at);
            self.at += self.step;
            let _ = producer.push(l);
            let _ = producer.push(r);
        }
        h.frame();
    }
}

#[test]
fn the_record_turned_over_is_named_by_its_new_side() {
    // The User's report: the panel names the wrong side. Side A is read
    // and named, then the record is turned over (side B), then back.
    let mut h = Harness::new("timecode sides");
    let (mut producer, consumer) = rtrb::RingBuffer::<f32>::new(FRAMES * 2 * 16);
    h.renderer
        .set_input(Some(InputFeed::new(consumer, 2, 4096)));
    h.app.settings.input_routing.decks[0] = Some((0, 1));
    h.app.settings.timecode.decks[0].on = true;
    let speed = fades_engine::timecode::SPEED_45 * 1.077;
    for (n, format) in [Format::TraktorA, Format::TraktorB, Format::TraktorA]
        .into_iter()
        .enumerate()
    {
        let mut record = Record::new(format, speed, 20_000.0 + 50_000.0 * n as f64);
        let name = format.definition().name;
        let start = Instant::now();
        loop {
            let state = h.app.engine_state().timecode[0];
            let read = state.is_some_and(|t| {
                t.format == Some(format) && t.signal == fades_engine::timecode::Signal::Ok
            });
            if read && h.app.settings.timecode.decks[0].detected == name {
                break;
            }
            assert!(
                start.elapsed() < Duration::from_secs(60),
                "turn {n}: {format:?} not named and read: detected {:?}, engine {state:?}",
                h.app.settings.timecode.decks[0].detected,
            );
            record.frame(&mut h, &mut producer);
        }
        // Two seconds more: the name stays.
        for _ in 0..170 {
            record.frame(&mut h, &mut producer);
            assert_eq!(
                h.app.settings.timecode.decks[0].detected, name,
                "turn {n}: the name changed while {format:?} played"
            );
        }
    }
}

#[test]
fn a_dvs_deck_ignores_the_buttons_it_no_longer_shows() {
    let mut h = timecode_on("dvs no transport", 0);
    let state = h.app.engine_state();
    for action in [
        Action::PlayPause { deck: 0 },
        Action::Cue { deck: 0 },
        Action::Cup { deck: 0 },
    ] {
        h.app.outbox.clear();
        h.app.execute(action, Trigger::Press, &state);
        assert!(
            h.app.outbox.is_empty(),
            "{action:?} does nothing on a DVS deck"
        );
    }
    h.app.outbox.clear();
    h.app
        .execute(Action::PlayPause { deck: 1 }, Trigger::Press, &state);
    assert!(!h.app.outbox.is_empty(), "a deck of tracks still plays");
}

/// In Exact nothing but the record moves the deck: turning to it lets go of
/// SYNC, and a hot cue, a loop or SYNC asked from anywhere does not reach
/// the engine. In Adaptive they do.
#[test]
fn an_exact_deck_takes_no_jump_loop_or_sync_and_an_adaptive_one_does() {
    use crate::timecode::NeedleDrop;
    use fades_engine::{DeckCommand, SyncCommand};
    let mut h = timecode_on("timecode exact", 0);
    h.app.settings.timecode.needle_drop = NeedleDrop::Adaptive;
    h.app.settings.timecode.decks[0].mode = Mode::Absolute;
    h.until_engine("the engine's timecode deck", |s| s.timecode[0].is_some());
    assert_eq!(h.app.exact_decks(), [false; fades_engine::DECKS]);
    let sync_on = || Command::Sync(SyncCommand::SetSync(0, true));
    h.app.outbox.push(sync_on());
    h.until_engine("SYNC on in Adaptive", |s| s.sync.synced[0]);
    h.app.settings.timecode.needle_drop = NeedleDrop::Exact;
    h.until_engine("SYNC let go in Exact", |s| !s.sync.synced[0]);
    h.app.outbox.push(sync_on());
    h.app
        .outbox
        .push(Command::Deck(0, DeckCommand::SetSlip(true)));
    h.until_engine("what is allowed arrives", |s| s.decks[0].slip);
    assert!(!h.app.engine_state().sync.synced[0], "SYNC was refused");
    // The other decks, and this one in REL, are as before.
    assert!(h.app.exact_decks()[0] && !h.app.exact_decks()[1]);
    h.app.settings.timecode.decks[0].mode = Mode::Relative;
    h.app.outbox.push(sync_on());
    h.until_engine("SYNC on in REL", |s| s.sync.synced[0]);
}
