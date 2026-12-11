//! The screen stays on while a deck plays, through the app's frame: a fake
//! inhibitor stands in for the system's.

use fades_control::Action;

use super::Harness;
use crate::keep_awake::KeepAwake;
use crate::keep_awake::fake::FakeInhibitor;

/// Deck A loaded, with the fake in place of the system's.
fn loaded(name: &str) -> (Harness, FakeInhibitor) {
    let mut h = Harness::new(name);
    let screen = FakeInhibitor::default();
    h.app.keep_awake = KeepAwake::new(Box::new(screen.clone()));
    let track = h.tracks(&["song"])[0];
    h.app.load_from_library(0, track);
    h.until_engine("deck A loads", |s| s.decks[0].loaded);
    h.frame();
    (h, screen)
}

fn play_pause(h: &mut Harness, playing: bool) {
    h.press(Action::PlayPause { deck: 0 });
    h.until_engine("deck A plays or stops", |s| s.decks[0].playing == playing);
    h.frame();
}

#[test]
fn the_screen_stays_on_while_a_deck_plays() {
    let (mut h, screen) = loaded("keep-awake");
    assert!(h.app.settings.keep_screen_awake, "on by default");
    assert!(!screen.held.get(), "loaded, not playing");
    play_pause(&mut h, true);
    assert!(screen.held.get(), "playing");
    h.frame();
    assert_eq!(screen.holds.get(), 1, "held once, not every frame");
    h.app.settings.keep_screen_awake = false;
    h.frame();
    assert!(!screen.held.get(), "the switch off");
    h.app.settings.keep_screen_awake = true;
    h.frame();
    assert!(screen.held.get());
    play_pause(&mut h, false);
    assert!(
        !screen.held.get(),
        "stopped: the system's settings apply again"
    );
    assert_eq!((screen.holds.get(), screen.releases.get()), (2, 2));
}

#[test]
fn the_screen_stays_on_while_a_performance_test_runs() {
    let (mut h, screen) = loaded("keep-awake-test");
    assert!(!screen.held.get(), "nothing plays");
    h.app.device_test.run = Some(crate::device_test::Handle::silent());
    h.frame();
    assert!(screen.held.get(), "the test's decks are not the player's");
    h.app.device_test.run = None;
    h.frame();
    assert!(!screen.held.get(), "the test over");
}
