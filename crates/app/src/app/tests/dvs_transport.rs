//! A DVS deck's transport row: its DVS and ABS/REL/INT buttons take the
//! place of PLAY and CUE, small, with the usual space between them, and the sync row no longer
//! carries them. Other decks keep PLAY and CUE.

use eframe::egui::Rect;
use fades_control::{Action, MappingSet};

use super::Harness;
use super::layout::themed;
use crate::controls::Controls;
use crate::status::DeckType;

/// Learn mode on, so every control names its action and place.
pub(super) fn learning(name: &str) -> Harness {
    let mut h = themed(name);
    h.app.controls = Some(Controls::detached_with(MappingSet {
        mappings: MappingSet::default_keyboard(),
        ..MappingSet::default()
    }));
    h.frame();
    h.app
        .controls
        .as_mut()
        .expect("the app's controls")
        .set_learning(true);
    h.frame();
    h.frame();
    h
}

/// Where the controls named `action` are drawn.
pub(super) fn places(h: &Harness, action: Action) -> Vec<Rect> {
    h.app
        .learn_view
        .targets
        .iter()
        .filter(|t| t.action == action)
        .map(|t| t.rect)
        .collect()
}

/// Where deck A's DVS button is drawn (it has no text: the icon only), read
/// in learn mode from a twin of the harness, so a test can click it.
pub(super) fn dvs_button_rect(name: &str) -> Rect {
    let mut h = learning(name);
    let mut picked = [None; fades_engine::DECKS];
    picked[0] = Some(DeckType::Timecode);
    h.app.apply_deck_types(picked);
    h.frame();
    h.frame();
    let found = places(&h, Action::TimecodeOn { deck: 0 });
    assert_eq!(found.len(), 1, "the DVS button: {found:?}");
    found[0]
}

#[test]
fn a_dvs_deck_has_its_dvs_and_mode_buttons_where_play_and_cue_are() {
    let mut h = learning("dvs transport");
    let deck = 0;
    let play = places(&h, Action::PlayPause { deck });
    let cue = places(&h, Action::Cue { deck });
    assert_eq!(
        (play.len(), cue.len()),
        (1, 1),
        "a track deck: PLAY and CUE"
    );
    assert_eq!(places(&h, Action::TimecodeMode { deck }), []);

    let mut picked = [None; fades_engine::DECKS];
    picked[deck] = Some(DeckType::Timecode);
    h.app.apply_deck_types(picked);
    h.frame();
    h.frame();
    assert_eq!(places(&h, Action::PlayPause { deck }), [], "no PLAY");
    assert_eq!(places(&h, Action::Cue { deck }), [], "no CUE");
    let dvs = places(&h, Action::TimecodeOn { deck });
    let mode = places(&h, Action::TimecodeMode { deck });
    assert_eq!((dvs.len(), mode.len()), (1, 1), "each button, once");
    assert_eq!(
        (dvs[0].min, dvs[0].height()),
        (play[0].min, play[0].height()),
        "the DVS button starts where PLAY started"
    );
    assert!(
        dvs[0].width() < play[0].width(),
        "and is small, not as wide as PLAY"
    );
    let gap = mode[0].min.x - dvs[0].max.x;
    assert!(
        (gap - 4.0).abs() < 1.0,
        "the usual space to the mode button: {gap}"
    );
    assert_eq!(mode[0].min.y, cue[0].min.y, "the mode button on CUE's row");
    assert_eq!(
        places(&h, Action::PlayPause { deck: 1 }).len(),
        1,
        "the other decks keep PLAY"
    );

    // Back to a track deck: PLAY and CUE again, no mode button.
    picked[deck] = Some(DeckType::Track);
    h.app.apply_deck_types(picked);
    h.frame();
    h.frame();
    assert_eq!(places(&h, Action::PlayPause { deck }), play);
    assert_eq!(places(&h, Action::Cue { deck }), cue);
    assert_eq!(places(&h, Action::TimecodeMode { deck }), []);
    assert_eq!(places(&h, Action::Cup { deck }).len(), 1, "and CUP");
}
