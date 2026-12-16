use fades_engine::timecode::log::{Record, Snapshot};
use fades_engine::timecode::policy::{Correction, Motion};
use fades_engine::timecode::watch::{Counts, Detail, Kind};
use fades_engine::timecode::{Format, Mode, Signal};

use super::clips::{Clip, Clips, GAP_S, MAX_CLIPS, Note, POST_S, PRE_S, wav};
use super::format::{self, Line};
use super::{Step, step};
use crate::prefs::Settings;

fn snapshot() -> Snapshot {
    Snapshot {
        position_s: Some(65.21),
        record_s: Some(63.002),
        pitch: 1.0003,
        forwards: true,
        level: 0.21,
        peak: 0.45,
        quality: 0.98,
        signal: Signal::Ok,
        valid_bits: 24,
        since_last_bit: 0.0004,
        inverted: false,
        rolling: true,
        coasting: false,
        following: false,
        synced: false,
        mode: Mode::Relative,
        format: Some(Format::ALL[3]),
        routing: (0, 1),
        phono: false,
        sample_rate: 44_100,
        frames: 512,
        xruns: 3,
        overruns: 1,
        motion: Motion::Roll { speed: 1.0003 },
        correction: Correction::None,
    }
}

fn record(kind: Kind, detail: Detail) -> Record {
    Record {
        kind,
        deck: 1,
        frame: 44_100 * 123,
        detail,
        snapshot: snapshot(),
        dropped: 0,
        clip_frames: 0,
        clip_dropped: 0,
    }
}

#[test]
fn a_jump_back_reads_with_its_numbers_its_state_and_its_clip() {
    let r = record(
        Kind::JumpBack,
        Detail::Moved {
            from: 65.21,
            to: 61.4,
        },
    );
    let line = format::entry(
        &r,
        &Line {
            clock: "18:03:12.345",
            xruns_before: 2,
            overruns_before: 1,
            clip: Some("clip x.wav"),
        },
    );
    assert!(
        line.starts_with(
            "18:03:12.345 t=123.000s deck B JUMP BACK: playhead 65.210 s -> 61.400 s \
             (-3.810 s, not asked for) | playhead 65.210 s, needle 63.002 s, pitch +1.0003 fwd, \
             level 0.2100, raw peak 0.4500, quality 0.98, signal ok, bits 24, last bit 0.4 ms, \
             rolling | relative, record #3 ("
        ),
        "{line}"
    );
    assert!(line.contains("in 1-2 line, 44100 Hz, block 512"), "{line}");
    assert!(line.contains("xruns 3 (+1), overruns 1 (+0)"), "{line}");
    assert!(
        line.contains("drive roll +1.0003, correction none"),
        "{line}"
    );
    assert!(line.ends_with(" | clip x.wav"), "{line}");
    // The log names no record.
    for f in Format::ALL {
        let name = f.definition().name;
        assert!(!line.contains(name), "{name}");
    }
}

#[test]
fn the_lock_and_the_summary_read_plainly() {
    let lost = Detail::Lock {
        last: Some(63.0),
        now: None,
        off_s: 0.0,
    };
    assert_eq!(format::what(Kind::LockLost, lost), "last read 63.000 s");
    let back = Detail::Lock {
        last: Some(63.0),
        now: Some(70.5),
        off_s: 0.42,
    };
    assert_eq!(
        format::what(Kind::LockBack, back),
        "needle 70.500 s after 0.420 s off (last read 63.000 s, +7.500 s)"
    );
    let mut counts = Counts::default();
    counts.add(Kind::Skip);
    counts.add(Kind::LockLost);
    counts.add(Kind::LockLost);
    assert_eq!(format::counts_text(&counts), "skip 1, lock lost 2");
    assert_eq!(format::counts_text(&Counts::default()), "nothing");
    let summary = Detail::Summary { counts, peak: 0.5 };
    assert_eq!(
        format::what(Kind::Summary, summary),
        "in the last second: skip 1, lock lost 2; raw peak max 0.5000"
    );
    assert_eq!(format::format_text(None), "record unknown");
}

/// `frames` frames of deck input, each frame's samples its own index.
fn frames(from: u64, n: u64) -> Vec<f32> {
    (from..from + n)
        .flat_map(|i| [i as f32, -(i as f32)])
        .collect()
}

#[test]
fn a_clip_holds_the_seconds_around_the_problem_once_they_arrived() {
    let rate = 100;
    let mut clips = Clips::new(4, rate);
    // 20 s of input, a problem at 12 s.
    let mut at = 0;
    while at < 12 * u64::from(rate) {
        clips.push(0, &frames(at, 10));
        at += 10;
    }
    let note = clips.event(0, at, || "one.wav".into());
    assert_eq!(note, Note::New("one.wav".into()));
    assert_eq!(
        clips.event(0, at + 50, || "two.wav".into()),
        Note::Same("one.wav".into()),
        "the clip waiting covers it"
    );
    while at < 16 * u64::from(rate) {
        clips.push(0, &frames(at, 10));
        at += 10;
        assert!(clips.ready().is_empty(), "the seconds after are not all in");
    }
    while at < 20 * u64::from(rate) {
        clips.push(0, &frames(at, 10));
        at += 10;
    }
    let ready = clips.ready();
    assert_eq!(ready.len(), 1);
    let Clip {
        name,
        rate: r,
        samples,
    } = &ready[0];
    assert_eq!((name.as_str(), *r), ("one.wav", rate));
    let len = ((PRE_S + POST_S) * f64::from(rate)) as usize;
    assert_eq!(samples.len(), 2 * len, "10 s of stereo");
    assert_eq!(samples[0], 700.0, "from 7 s");
    assert_eq!(samples[1], -700.0);
    assert_eq!(*samples.last().unwrap(), -1699.0, "to 17 s");
    // The WAV holds them all as 32-bit floats.
    let bytes = wav(&ready[0]);
    assert_eq!(&bytes[..4], b"RIFF");
    assert_eq!(bytes.len(), 58 + samples.len() * 4);
}

#[test]
fn clips_are_limited_per_deck_and_per_session() {
    let rate = 100;
    let gap = (GAP_S * f64::from(rate)) as u64;
    let mut clips = Clips::new(4, rate);
    assert!(matches!(clips.event(0, 1000, || "a".into()), Note::New(_)));
    let far = 1000 + (POST_S * f64::from(rate)) as u64;
    assert_eq!(clips.event(0, far + 10, || "b".into()), Note::TooSoon);
    assert!(matches!(
        clips.event(0, 1000 + gap, || "c".into()),
        Note::New(_)
    ));
    let mut taken = 2;
    let mut at = 0;
    while taken < MAX_CLIPS {
        for d in 1..4 {
            if taken < MAX_CLIPS {
                assert!(matches!(clips.event(d, at, || "d".into()), Note::New(_)));
                taken += 1;
            }
        }
        at += 10 * gap;
    }
    assert_eq!(clips.event(3, at + 100 * gap, || "e".into()), Note::Limit);
    assert!(Note::Limit.text().contains("12"));
}

#[test]
fn a_new_tap_gives_what_waits_and_starts_the_decks_again() {
    let mut clips = Clips::new(4, 100);
    clips.push(2, &frames(0, 300));
    assert!(matches!(clips.event(2, 300, || "a".into()), Note::New(_)));
    clips.push(2, &frames(300, 100));
    let left = clips.restart(48_000);
    assert_eq!(left.len(), 1);
    assert_eq!(left[0].samples.len(), 2 * 400, "what had arrived");
    assert_eq!(clips.flush(), []);
}

#[test]
fn the_log_starts_taps_and_stops_as_the_switches_say() {
    assert_eq!(step(None, true, false, None, None), Step::Keep);
    assert_eq!(
        step(Some(false), true, false, None, None),
        Step::Tap {
            clips: false,
            start: true
        }
    );
    assert_eq!(step(Some(false), true, true, Some(false), None), Step::Keep);
    assert_eq!(
        step(Some(true), true, true, Some(false), None),
        Step::Tap {
            clips: true,
            start: false
        },
        "clips switched on: a new tap, the same file"
    );
    assert_eq!(
        step(Some(true), true, true, None, None),
        Step::Tap {
            clips: true,
            start: false
        },
        "a new engine: a new tap"
    );
    assert_eq!(step(Some(true), false, true, None, None), Step::Keep);
    assert_eq!(step(None, true, true, Some(true), None), Step::Stop);
    assert_eq!(
        step(Some(true), true, false, None, Some(true)),
        Step::Keep,
        "a failed start is not tried every frame"
    );
}

#[test]
fn the_switches_are_off_by_default_saved_and_read_tolerantly() {
    let s = Settings::default();
    assert!(!s.dvs_log && !s.dvs_clips);
    let (s, rejected) = Settings::from_json(r#"{"row_height": 30.0}"#);
    assert!(!s.dvs_log && !s.dvs_clips, "files from before the switches");
    assert!(rejected.is_empty(), "{rejected:?}");
    let on = Settings {
        dvs_log: true,
        dvs_clips: true,
        ..Settings::default()
    };
    let (back, rejected) = Settings::from_json(&on.to_json().unwrap());
    assert!(back.dvs_log && back.dvs_clips);
    assert!(rejected.is_empty(), "{rejected:?}");
    let (s, rejected) = Settings::from_json(r#"{"dvs_log": "yes", "dvs_clips": true}"#);
    assert!(!s.dvs_log && s.dvs_clips, "unreadable: the default");
    assert_eq!(rejected, ["dvs_log"]);
}
