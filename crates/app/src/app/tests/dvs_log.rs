//! The DVS log, switched on in the settings: a timecode deck fed a record
//! whose needle jumps grooves writes the jump to the log and, with clips
//! on, the input around it as a WAV file of about 10 seconds.

use std::time::{Duration, Instant};

use fades_engine::input::InputFeed;
use fades_engine::timecode::{Format, Generator, Signal};

use super::{Harness, RATE};
use crate::status::DeckType;
use crate::timecode::dvs_log::clips::{POST_S, PRE_S};

/// Frames rendered per frame.
const FRAMES: usize = 512;

/// Feeds the record from cycle `at` at normal speed for `seconds`; with
/// `ui`, a frame of the interface follows each block. Without, the blocks
/// render faster than the input would come: a pause each second lets the
/// log's thread (every 50 ms) empty its rings, as it does in real time.
fn play(h: &mut Harness, producer: &mut rtrb::Producer<f32>, at: &mut f64, seconds: f64, ui: bool) {
    let def = Format::TraktorA.definition();
    let generator = Generator::new(Format::TraktorA, 0, def.length - 1);
    let step = f64::from(def.resolution) / f64::from(RATE);
    let mut out = vec![0.0; 2 * FRAMES];
    let per_second = RATE as usize / FRAMES;
    for n in 0..(seconds * f64::from(RATE) / FRAMES as f64) as usize {
        if !ui && n % per_second == 0 {
            std::thread::sleep(Duration::from_millis(150));
        }
        for _ in 0..FRAMES {
            let (l, r) = generator.frame(*at);
            *at += step;
            let _ = producer.push(l);
            let _ = producer.push(r);
        }
        if ui {
            h.frame();
        } else {
            h.renderer.render(&mut out, 2, None);
        }
    }
}

#[test]
fn a_needle_jump_is_logged_with_a_clip_of_the_seconds_around_it() {
    let mut h = Harness::new("dvs log");
    let dir = h.dir.join("DVS");
    h.app.timecode.log.dir = Some(dir.clone());
    let (mut producer, consumer) = rtrb::RingBuffer::<f32>::new(FRAMES * 2 * 16);
    h.renderer
        .set_input(Some(InputFeed::new(consumer, 2, 4096)));
    let mut picked = [None; fades_engine::DECKS];
    picked[0] = Some(DeckType::Timecode);
    h.app.apply_deck_types(picked);
    h.app.settings.input_routing.decks[0] = Some((0, 1));
    h.app.settings.timecode.decks[0].record = "traktor_a".into();
    h.app.settings.dvs_log = true;
    h.app.settings.dvs_clips = true;
    let mut at = 100_000.0;
    let start = Instant::now();
    while !h.app.engine_state().timecode[0].is_some_and(|t| t.signal == Signal::Ok) {
        assert!(
            start.elapsed() < Duration::from_secs(60),
            "timed out: the record read"
        );
        play(&mut h, &mut producer, &mut at, 0.05, true);
    }
    play(&mut h, &mut producer, &mut at, PRE_S + 0.5, false);
    // The needle jumps back a groove (1.8 s of record at 33 rpm).
    at -= 1.8 * f64::from(Format::TraktorA.definition().resolution);
    play(&mut h, &mut producer, &mut at, POST_S + 1.0, false);
    h.app.timecode.log.finish();

    let names: Vec<String> = std::fs::read_dir(&dir)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    let log = names
        .iter()
        .find(|n| {
            std::path::Path::new(n)
                .extension()
                .is_some_and(|e| e == "log")
        })
        .expect("a log");
    let text = std::fs::read_to_string(dir.join(log)).unwrap();
    assert!(text.starts_with("Fades DVS log, version "), "{text}");
    assert!(text.contains("deck A: input 1-2, record #"), "{text}");
    // The decoder loses the code at the jump and reads it again where
    // the needle landed.
    let jump = text
        .lines()
        .find(|l| l.contains("deck A RESYNC"))
        .unwrap_or_else(|| panic!("no jump logged:\n{text}"));
    let back = text
        .lines()
        .skip_while(|l| !l.contains("deck A RESYNC"))
        .find(|l| l.contains("deck A LOCK BACK"))
        .unwrap_or_else(|| panic!("the code not read again:\n{text}"));
    assert!(
        back.contains(" s, -1.7") || back.contains(" s, -1.8"),
        "{back}"
    );
    let clip = jump
        .split(" | clip ")
        .nth(1)
        .unwrap_or_else(|| panic!("no clip named: {jump}"));
    assert!(names.iter().any(|n| n == clip), "{clip} in {names:?}");
    let bytes = std::fs::metadata(dir.join(clip)).unwrap().len();
    let frames = (bytes - 58) / 8;
    let want = ((PRE_S + POST_S) * f64::from(RATE)) as u64;
    assert!(
        frames.abs_diff(want) <= FRAMES as u64,
        "{frames} frames, not about {want}:\n{text}"
    );
    assert!(text.trim_end().ends_with("log closed"), "{text}");
}
