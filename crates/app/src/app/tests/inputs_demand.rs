//! The device's inputs are asked open only while something reads them: a
//! live input deck, the input pages of Preferences.

use super::Harness;
use crate::prefs::Section;

fn wanted(h: &Harness) -> bool {
    h.app
        .engine
        .as_ref()
        .is_ok_and(fades_engine::Engine::inputs_wanted)
}

#[test]
fn a_live_input_deck_wants_the_inputs_and_turning_it_back_lets_them_go() {
    let mut h = Harness::new("inputs follow a live deck");
    h.frame();
    assert!(!wanted(&h), "nothing reads them");
    let state = h.app.engine_state();
    h.app.set_live(1, true, &state);
    h.frame();
    assert!(wanted(&h), "the live deck reads them");
    let state = h.app.engine_state();
    h.app.set_live(1, false, &state);
    h.frame();
    assert!(!wanted(&h), "back to a track deck");
}

#[test]
fn the_input_page_of_preferences_wants_them_while_it_is_open() {
    let mut h = Harness::new("inputs follow the input page");
    h.app.prefs.open_section(&h.ctx, Section::InputRouting);
    h.frame();
    assert!(wanted(&h), "its meters read them");
    h.app.prefs.toggle();
    h.frame();
    assert!(!wanted(&h));
}
