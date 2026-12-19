//! The input calibration through the whole app: Auto on a record whose
//! channels are unequal and nearly in phase stores the input's correction,
//! the engine applies it (the scope turns round) and the panel shows it;
//! Reset clears it; Auto refuses without a signal. Without Auto, Fades
//! measures the input once per session, when its record first plays steadily.

use std::time::{Duration, Instant};

use fades_engine::input::InputFeed;
use fades_engine::timecode::estimate::axes_ratio;
use fades_engine::timecode::{Correction, Format, Generator, Signal};

use super::Harness;
use crate::timecode::calibration::{AutoView, Calibrate, Refusal};

/// Frames the harness renders per frame (`Harness::frame`).
const FRAMES: usize = 512;
/// The distortion: the right channel at half the left's level, and 60° of
/// the left in it.
const RIGHT: f64 = 0.5;
const MIX_DEG: f64 = 60.0;

/// A record playing into the input, distorted.
struct Record {
    generator: Generator,
    step: f64,
    at: f64,
}

impl Record {
    fn new() -> Self {
        let def = Format::TraktorA.definition();
        Record {
            generator: Generator::new(Format::TraktorA, 0, def.length - 1),
            step: f64::from(def.resolution) / 44_100.0,
            at: 5_000.0,
        }
    }

    fn frame(&mut self, h: &mut Harness, producer: &mut rtrb::Producer<f32>) {
        let (sin, cos) = MIX_DEG.to_radians().sin_cos();
        for _ in 0..FRAMES {
            let (l, r) = self.generator.frame(self.at);
            let (l, r) = (f64::from(l), f64::from(r));
            self.at += self.step;
            let _ = producer.push(l as f32);
            let _ = producer.push((RIGHT * (r * cos + l * sin)) as f32);
        }
        h.frame();
    }
}

fn dvs_on_input(name: &str) -> (Harness, rtrb::Producer<f32>) {
    let mut h = Harness::new(name);
    let (producer, consumer) = rtrb::RingBuffer::<f32>::new(FRAMES * 2 * 16);
    h.renderer
        .set_input(Some(InputFeed::new(consumer, 2, 4096)));
    h.app.settings.input_routing.decks[0] = Some((0, 1));
    h.app.settings.timecode.decks[0].on = true;
    h.app.settings.timecode.decks[0].record = "traktor_a".into();
    (h, producer)
}

#[test]
fn auto_corrects_a_distorted_input_and_reset_clears_it() {
    let (mut h, mut producer) = dvs_on_input("dvs calibration auto");
    let mut record = Record::new();
    let start = Instant::now();
    while !h.app.engine_state().timecode[0]
        .is_some_and(|t| t.signal != Signal::None && t.pitch > 0.9)
    {
        assert!(start.elapsed() < Duration::from_secs(60), "timed out: read");
        record.frame(&mut h, &mut producer);
    }
    let before = axes_ratio(&h.app.timecode.deck_monitor(0).points);
    assert!(before > 2.0, "a thin ellipse first: {before}");

    h.app.calibrate_dvs(0, Calibrate::Auto);
    let start = Instant::now();
    loop {
        record.frame(&mut h, &mut producer);
        match h.app.timecode.deck_monitor(0).auto {
            AutoView::Measuring(_) => {}
            AutoView::Done => break,
            other => panic!("Auto ended with {other:?}"),
        }
        assert!(start.elapsed() < Duration::from_secs(60), "timed out: Auto");
    }
    let stored = h.app.settings.timecode.calibrations.get(Some((0, 1)));
    let balance = 20.0 * (1.0 / RIGHT).log10();
    assert!(
        (f64::from(stored.balance_db) - balance).abs() < 0.5
            && (f64::from(stored.phase_deg) - MIX_DEG).abs() < 2.0,
        "{stored:?}"
    );
    // Another input has none.
    assert!(
        h.app
            .settings
            .timecode
            .calibrations
            .get(Some((2, 3)))
            .is_none()
    );

    // The engine applies it: the scope turns round; the panel shows it.
    for _ in 0..30 {
        record.frame(&mut h, &mut producer);
    }
    let after = axes_ratio(&h.app.timecode.deck_monitor(0).points);
    assert!(after < 1.15, "round once corrected: {after}");
    let panel = h.app.decks[0].dvs.as_deref().expect("a DVS deck");
    assert_eq!(panel.correction, stored);
    assert_eq!(
        h.app.engine_state().timecode[0].map(|t| t.signal),
        Some(Signal::Ok)
    );

    // Saved and read back.
    let json = serde_json::to_string(&h.app.settings.timecode).unwrap();
    let back: crate::timecode::TimecodeSettings = serde_json::from_str(&json).unwrap();
    assert_eq!(back.calibrations, h.app.settings.timecode.calibrations);

    // A second Auto on the corrected input finds the same correction.
    h.app.calibrate_dvs(0, Calibrate::Auto);
    while h.app.timecode.deck_monitor(0).auto != AutoView::Done {
        assert!(
            start.elapsed() < Duration::from_secs(120),
            "timed out: again"
        );
        record.frame(&mut h, &mut producer);
    }
    let again = h.app.settings.timecode.calibrations.get(Some((0, 1)));
    assert!(
        (again.balance_db - stored.balance_db).abs() < 0.3
            && (again.phase_deg - stored.phase_deg).abs() < 1.0,
        "{again:?} against {stored:?}"
    );

    // Reset: no correction, the ellipse is back.
    h.app.calibrate_dvs(0, Calibrate::Set(Correction::NONE));
    assert!(
        h.app
            .settings
            .timecode
            .calibrations
            .get(Some((0, 1)))
            .is_none()
    );
    for _ in 0..30 {
        record.frame(&mut h, &mut producer);
    }
    assert!(h.app.decks[0].dvs.as_deref().unwrap().correction.is_none());
    assert!(axes_ratio(&h.app.timecode.deck_monitor(0).points) > 2.0);
}

#[test]
fn auto_refuses_without_a_signal() {
    let (mut h, _producer) = dvs_on_input("dvs calibration silent");
    let start = Instant::now();
    while h.app.engine_state().timecode[0].is_none() {
        assert!(start.elapsed() < Duration::from_secs(60), "the decoder");
        h.frame();
    }
    // Past the decoder's 50 ms without a bit.
    for _ in 0..20 {
        h.frame();
    }
    h.app.calibrate_dvs(0, Calibrate::Auto);
    h.frame();
    assert_eq!(
        h.app.timecode.deck_monitor(0).auto,
        AutoView::Refused(Refusal::NoSignal)
    );
    assert!(
        h.app
            .settings
            .timecode
            .calibrations
            .get(Some((0, 1)))
            .is_none()
    );
}

/// Plays the record until `done` (at most a minute).
fn play_until(
    h: &mut Harness,
    record: &mut Record,
    producer: &mut rtrb::Producer<f32>,
    what: &str,
    done: impl Fn(&mut Harness) -> bool,
) {
    let start = Instant::now();
    while !done(h) {
        assert!(
            start.elapsed() < Duration::from_secs(60),
            "timed out: {what}"
        );
        record.frame(h, producer);
    }
}

/// Frames for longer than a measure takes.
const MEASURED: usize = 3 * 44_100 / FRAMES;

fn stored(h: &Harness) -> Correction {
    h.app.settings.timecode.calibrations.get(Some((0, 1)))
}

#[test]
fn an_input_is_measured_by_itself_once_per_session() {
    let (mut h, mut producer) = dvs_on_input("dvs calibration by itself");
    // What an earlier session measured, now wrong.
    h.app.settings.timecode.calibrations = h.app.settings.timecode.calibrations.measured(
        (0, 1),
        Correction {
            balance_db: 0.0,
            phase_deg: 30.0,
        },
    );
    let mut record = Record::new();
    play_until(&mut h, &mut record, &mut producer, "measured", |h| {
        h.app.timecode.deck_monitor(0).auto == AutoView::Done
    });
    let first = stored(&h);
    assert!(
        (f64::from(first.phase_deg) - MIX_DEG).abs() < 2.0,
        "{first:?}"
    );
    assert!(!h.app.settings.timecode.calibrations.by_hand((0, 1)));

    // Not again this session, also after a reset.
    h.app.calibrate_dvs(0, Calibrate::Set(Correction::NONE));
    for _ in 0..MEASURED {
        record.frame(&mut h, &mut producer);
    }
    assert!(stored(&h).is_none());
    assert_eq!(h.app.timecode.deck_monitor(0).auto, AutoView::Idle);

    // The next session does.
    h.app.timecode.forget();
    play_until(&mut h, &mut record, &mut producer, "measured again", |h| {
        h.app.timecode.deck_monitor(0).auto == AutoView::Done
    });
    assert!((stored(&h).phase_deg - first.phase_deg).abs() < 2.0);
}

#[test]
fn an_input_set_by_hand_is_left_alone() {
    let (mut h, mut producer) = dvs_on_input("dvs calibration by hand");
    let hand = Correction {
        balance_db: 6.0,
        phase_deg: 50.0,
    };
    h.app.settings.timecode.calibrations = h
        .app
        .settings
        .timecode
        .calibrations
        .set_by_hand((0, 1), hand);
    let mut record = Record::new();
    play_until(&mut h, &mut record, &mut producer, "read", |h| {
        h.app.engine_state().timecode[0].is_some_and(|t| t.signal == Signal::Ok)
    });
    for _ in 0..MEASURED {
        record.frame(&mut h, &mut producer);
    }
    assert_eq!(stored(&h), hand);
    assert_eq!(h.app.timecode.deck_monitor(0).auto, AutoView::Idle);
}

#[test]
fn a_hand_on_the_record_puts_the_measure_off() {
    let (mut h, mut producer) = dvs_on_input("dvs calibration touched");
    let mut record = Record::new();
    let measuring =
        |h: &mut Harness| matches!(h.app.timecode.deck_monitor(0).auto, AutoView::Measuring(_));
    play_until(&mut h, &mut record, &mut producer, "measuring", measuring);
    // Slowed to a stop and back: the measure is dropped, nothing stored.
    let normal = record.step;
    record.step = normal * 0.2;
    for _ in 0..10 {
        record.frame(&mut h, &mut producer);
    }
    assert!(!measuring(&mut h) && stored(&h).is_none());
    record.step = normal;
    play_until(&mut h, &mut record, &mut producer, "measured", |h| {
        h.app.timecode.deck_monitor(0).auto == AutoView::Done
    });
    assert!((f64::from(stored(&h).phase_deg) - MIX_DEG).abs() < 2.0);
}
