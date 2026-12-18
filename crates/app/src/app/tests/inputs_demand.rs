//! The device's inputs are asked open only while something reads them: a
//! live input deck, the input pages of Preferences (on the iPhone and iPad
//! only their open list of the input pairs).

use eframe::egui::{PointerButton, Pos2};
use fades_engine::Engine;

use super::Harness;
use super::cues::{click, frame_with, texts};
use crate::inputs_wanted::Opening;
use crate::prefs::Section;

fn wanted(h: &Harness) -> bool {
    h.app.engine.as_ref().is_ok_and(Engine::inputs_wanted)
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

/// The middle of the Input FX Send's list button: the "None" on its row.
fn input_pairs_button(h: &mut Harness) -> Pos2 {
    h.frame();
    let all = texts(&frame_with(h, Vec::new()));
    let row = all
        .iter()
        .find(|(t, _)| t == "Input FX Send (Ext)")
        .expect("the row")
        .1;
    all.iter()
        .find(|(t, r)| t == "None" && row.y_range().contains(r.center().y))
        .expect("its list")
        .1
        .center()
}

/// On the iPhone and iPad (the User): Preferences leave the device to
/// another app; only the open list of the input pairs asks for it.
#[test]
fn where_the_inputs_drop_the_output_only_their_open_list_wants_them() {
    let mut h = Harness::new("inputs follow the open list");
    h.app.audio_device.opening_inputs = Opening::DropsOutput;
    for section in [Section::AudioSetup, Section::Dvs, Section::Performance] {
        h.app.prefs.open_section(&h.ctx, section);
        h.frame();
        h.frame();
        assert!(!wanted(&h), "{section:?}");
    }
    h.app.prefs.open_section(&h.ctx, Section::AudioSetup);
    let button = input_pairs_button(&mut h);
    click(&mut h, button, PointerButton::Primary);
    h.frame();
    h.frame();
    assert!(wanted(&h), "the list shows the pairs");
    click(&mut h, button, PointerButton::Primary);
    h.frame();
    h.frame();
    assert!(!wanted(&h), "closed again");
}

#[test]
fn opening_preferences_does_not_take_the_device_again_there() {
    let mut h = Harness::new("preferences leave the device alone");
    h.app.audio_device.opening_inputs = Opening::DropsOutput;
    h.app.engine = Ok(Engine::offline_resting(44_100));
    let resting = |h: &Harness| h.app.engine.as_ref().is_ok_and(Engine::resting);
    // The new engine is told its effects first: that takes the device.
    h.ui_frame();
    h.ui_frame();
    assert!(h.app.close_audio());
    h.ui_frame();
    assert!(resting(&h), "let go of before Preferences open");
    h.app.prefs.toggle();
    assert!(h.app.prefs.shows(Section::AudioSetup), "the first page");
    for _ in 0..3 {
        h.ui_frame();
    }
    assert!(resting(&h));
    assert!(!h.app.audio_device.worker.busy(), "nothing asked of it");
}
