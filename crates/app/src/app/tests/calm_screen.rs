//! The screen draws less often while a realtime separation or a
//! Performance test runs (`repaint`): the model shares the graphics
//! processor with it.

use std::time::{Duration, Instant};

use fades_control::{Action, Trigger};

use super::Harness;
use super::idle_sleep::frame_delay;
use crate::device_test::Handle;
use crate::repaint::{IDLE, SEPARATING_FRAME, TEST_PAGE};

/// Deck A loaded with a plain track and playing.
fn playing(name: &str) -> Harness {
    let mut h = Harness::new(name);
    let ids = h.tracks(&["one"]);
    h.app.load_from_library(0, ids[0]);
    h.until("deck A loads", |a| {
        a.decks[0].plain_audio().is_some() && !a.decks[0].is_busy()
    });
    h.until_engine("the engine has it", |s| s.decks[0].loaded);
    let state = h.app.engine_state();
    h.app
        .execute(Action::PlayPause { deck: 0 }, Trigger::Press, &state);
    h.app.flush();
    h.until_engine("it plays", |s| s.decks[0].playing);
    h
}

/// Starts deck A's realtime stems with the worker held, so the job stays
/// (without the model it would end at once).
fn separate_held(h: &mut Harness) {
    h.app.browser.stem_jobs().hold.set(true);
    let ctx = h.ctx.clone();
    h.app.start_live_stems(0, &ctx);
    assert!(h.app.browser.stem_jobs().live_running(), "the job waits");
}

/// The delay a frame asks for once what slides in has (the toast saying
/// why the stems cannot come asks for every refresh while it moves).
fn settled_delay(h: &mut Harness) -> Duration {
    let start = Instant::now();
    loop {
        let delay = frame_delay(h);
        if delay > Duration::ZERO || start.elapsed() > Duration::from_secs(5) {
            return delay;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// Whether `delay` keeps the pace `interval`, counted from the frame's
/// start: what is left of it after the frame's own work, and never zero
/// (egui takes that as two frames at once).
fn paced(delay: Duration, interval: Duration) -> bool {
    delay > Duration::ZERO && delay <= interval
}

fn release(h: &mut Harness) {
    h.app.browser.stem_jobs().stop_live(0);
    h.app.browser.stem_jobs().hold.set(false);
}

#[test]
fn a_playing_deck_draws_about_thirty_times_a_second_while_its_stems_separate() {
    let mut h = playing("calm screen live");
    assert_eq!(frame_delay(&mut h), Duration::ZERO, "every refresh");
    separate_held(&mut h);
    let delay = settled_delay(&mut h);
    assert!(paced(delay, SEPARATING_FRAME), "{delay:?}");
    release(&mut h);
    assert!(!h.app.browser.stem_jobs().live_running());
    assert_eq!(frame_delay(&mut h), Duration::ZERO, "every refresh again");
}

#[test]
fn a_running_performance_test_draws_its_page_a_few_times_a_second() {
    let mut h = Harness::new("calm screen test");
    // Enough frames for the screen to settle: a scroll bar that shows at
    // first (the left pane is taller than the test's window) fades in
    // over a few frames, drawing every refresh until it is done.
    for _ in 0..30 {
        h.frame();
    }
    let idle = frame_delay(&mut h);
    assert!(paced(idle, IDLE), "{idle:?}");
    h.app.device_test.run = Some(Handle::silent());
    let test = frame_delay(&mut h);
    assert!(paced(test, TEST_PAGE) && test > IDLE, "{test:?}");
}

/// Frames drawn in a second of wall time, each drawn when the last one
/// asked (and no sooner than a 60 Hz screen's next refresh).
fn frames_in_a_second(h: &mut Harness) -> u32 {
    let refresh = Duration::from_secs_f64(1.0 / 60.0);
    let start = Instant::now();
    let mut frames = 0;
    while start.elapsed() < Duration::from_secs(1) {
        let began = Instant::now();
        let wait = frame_delay(h).max(refresh);
        frames += 1;
        std::thread::sleep(wait.saturating_sub(began.elapsed()));
    }
    frames
}

#[test]
#[ignore = "a measure: run with --ignored --nocapture"]
fn frames_a_second_with_a_deck_playing_before_and_while_it_separates() {
    let mut h = playing("calm screen count");
    let before = frames_in_a_second(&mut h);
    separate_held(&mut h);
    settled_delay(&mut h);
    let separating = frames_in_a_second(&mut h);
    release(&mut h);
    println!(
        "a deck playing on a 60 Hz screen: {before} frames a second; while its stems separate: {separating}"
    );
}
