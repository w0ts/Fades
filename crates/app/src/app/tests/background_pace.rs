//! Background work and playback: while a deck plays the analysis, the
//! measures and the rescan take one track at a time (`background_pace`).

use fades_engine::EngineState;

use super::Harness;

#[test]
fn a_playing_deck_paces_the_background_and_a_quiet_app_does_not() {
    let mut h = Harness::new("background-pace");
    let mut state = EngineState::default();
    h.app.pace_background(&state);
    assert!(!h.app.browser.background_paced(), "nothing has played");
    state.decks[0].playing = true;
    h.app.pace_background(&state);
    assert!(h.app.browser.background_paced(), "a deck plays");
    state.decks[0].playing = false;
    h.app.pace_background(&state);
    assert!(
        h.app.browser.background_paced(),
        "it stays paced for a few seconds after the sound stops"
    );
    h.app.last_sound = None;
    h.app.pace_background(&state);
    assert!(!h.app.browser.background_paced(), "long after the sound");
}
