//! The touch hub's deck choice, the same on a phone and an iPad: A/B and
//! C/D (the iPad adds A/B/C/D, all four decks), their order in the column,
//! what each shows, and that the stack of buttons fits the iPad screens
//! with a finger's room each. A Mac window is never a touch device, so the
//! buttons are drawn straight from the column's own function.

use eframe::egui::{self, Rect, vec2};
use fades_engine::EngineState;

use super::{Harness, tablet};
use crate::hub::Slide;

/// The iPad screens the layout has to fit, upright and on its side.
const IPADS: [(f32, f32); 6] = [
    (1180.0, 820.0),
    (820.0, 1180.0),
    (1024.0, 768.0),
    (768.0, 1024.0),
    (1366.0, 1024.0),
    (1024.0, 1366.0),
];

fn texts(shape: &egui::Shape, out: &mut Vec<(String, Rect)>) {
    match shape {
        egui::Shape::Vec(shapes) => shapes.iter().for_each(|s| texts(s, out)),
        egui::Shape::Text(t) => {
            out.push((t.galley.text().to_owned(), t.visual_bounding_rect()));
        }
        _ => {}
    }
}

/// The texts of the buttons (with their rects) one frame of the column draws,
/// stacked as the right column stacks an iPad's: `gap` between them.
pub(super) fn buttons(h: &mut Harness, phone: bool, gap: f32, height: f32) -> Vec<(String, Rect)> {
    let state = EngineState::default();
    let input = egui::RawInput {
        screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, vec2(400.0, height))),
        ..egui::RawInput::default()
    };
    let app = &mut h.app;
    let mut found = Vec::new();
    let mut output = h.ctx.run_ui(input, |ui| {
        ui.spacing_mut().item_spacing.y = gap;
        app.touch_screen_buttons(
            ui,
            &state,
            vec2(100.0, crate::app::hub::BUTTON_HEIGHT),
            phone,
        );
    });
    output.textures_delta.clear();
    output
        .shapes
        .iter()
        .for_each(|c| texts(&c.shape, &mut found));
    found
}

pub(super) fn tap(h: &mut Harness, phone: bool, label: &str) {
    let at = buttons(h, phone, 4.0, 400.0)
        .into_iter()
        .find(|(t, _)| t == label)
        .unwrap_or_else(|| panic!("no {label}"))
        .1
        .center();
    for pressed in [true, false] {
        let input = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, vec2(400.0, 400.0))),
            events: vec![
                egui::Event::PointerMoved(at),
                egui::Event::PointerButton {
                    pos: at,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: egui::Modifiers::NONE,
                },
            ],
            ..egui::RawInput::default()
        };
        let state = EngineState::default();
        let app = &mut h.app;
        let mut output = h.ctx.run_ui(input, |ui| {
            app.touch_screen_buttons(
                ui,
                &state,
                vec2(100.0, crate::app::hub::BUTTON_HEIGHT),
                phone,
            );
        });
        output.textures_delta.clear();
    }
}

pub(super) fn harness(name: &str, decks: usize) -> Harness {
    let mut h = tablet(name);
    h.app.settings.deck_count = decks;
    h
}

/// The decks the main screen shows (first, how many).
pub(super) fn shown(h: &Harness, phone: bool) -> (usize, usize) {
    (h.app.main_first(phone), h.app.main_deck_count(phone))
}

#[test]
fn the_column_has_ab_cd_abcd_library_mixer_in_order_on_both_and_two_decks_have_no_cd_or_abcd() {
    let mut h = harness("pair-order", 4);
    let labels = |v: Vec<(String, Rect)>| v.into_iter().map(|(t, _)| t).collect::<Vec<_>>();
    assert_eq!(
        labels(buttons(&mut h, false, 4.0, 400.0)),
        ["A/B", "C/D", "A/B/C/D", "Library", "Mixer"]
    );
    assert_eq!(
        labels(buttons(&mut h, true, 1.5, 400.0)),
        ["A/B", "C/D", "A/B/C/D", "Library", "Mixer"]
    );
    for phone in [true, false] {
        h.app.settings.deck_count = 2;
        assert_eq!(
            labels(buttons(&mut h, phone, 4.0, 400.0)),
            ["A/B", "Library", "Mixer"],
            "two decks (phone {phone})"
        );
    }
}

#[test]
fn the_pairs_switch_by_the_same_rules_on_both() {
    for phone in [true, false] {
        let mut h = harness("pair-rules", 4);
        h.app.settings.hub_main = false;
        h.app.hub_slide = Some(Slide::Library);
        h.app.settings.main_four = false;
        tap(&mut h, phone, "C/D");
        assert!(
            h.app.settings.hub_main && h.app.hub_slide.is_none(),
            "main screen"
        );
        assert!(h.app.settings.main_cd);
        assert_eq!(shown(&h, phone), (2, 2), "C and D (phone {phone})");
        tap(&mut h, phone, "A/B");
        assert!(!h.app.settings.main_cd);
        assert_eq!(shown(&h, phone), (0, 2), "A and B (phone {phone})");
        // Two decks: no pair to turn to.
        h.app.settings.main_cd = true;
        h.app.settings.deck_count = 2;
        assert_eq!(shown(&h, phone), (0, 2), "two decks (phone {phone})");
        assert!(
            buttons(&mut h, phone, 4.0, 400.0)
                .iter()
                .all(|(t, _)| t != "C/D")
        );
    }
}

#[test]
fn the_ipads_abcd_shows_all_four_and_a_pair_takes_it_back() {
    let mut h = harness("pair-four", 4);
    tap(&mut h, false, "A/B/C/D");
    assert!(h.app.settings.main_four);
    assert_eq!(shown(&h, false), (0, 4));
    // The phone's four are its own: what the iPad saved does not start them.
    assert_eq!(shown(&h, true).1, 2);
    tap(&mut h, false, "C/D");
    assert!(!h.app.settings.main_four);
    assert_eq!(shown(&h, false), (2, 2));
}

#[test]
fn the_ipads_buttons_do_not_overlap_and_are_a_fingers_size_on_every_screen() {
    const { assert!(crate::app::hub::BUTTON_HEIGHT >= crate::phone::TOUCH_TARGET) };
    for (w, high) in IPADS {
        let mut h = harness("pair-fit", 4);
        let stack = buttons(&mut h, false, crate::app::hub::TOUCH_GROUP_GAP, high);
        let height = (crate::app::hub::BUTTON_HEIGHT + crate::app::hub::TOUCH_GROUP_GAP) * 6.0;
        assert!(
            height < high.min(w) / 2.0,
            "{w}x{high}: six buttons take {height}"
        );
        for pair in stack.windows(2) {
            assert!(
                pair[0].1.bottom() <= pair[1].1.top(),
                "{w}x{high}: {pair:?}"
            );
        }
    }
}

#[test]
fn a_deck_of_the_other_pair_switches_the_ipad_between_a_b_and_c_d_but_never_leaves_the_four() {
    let mut h = harness("pair-follow", 4);
    h.app.settings.main_four = false;
    h.app.settings.main_cd = false;
    h.app.show_deck_on_main(3);
    assert!(h.app.settings.main_cd && !h.app.settings.main_four);
    h.app.show_deck_on_main(0);
    assert!(!h.app.settings.main_cd && !h.app.settings.main_four);
    h.app.settings.main_four = true;
    h.app.show_deck_on_main(2);
    assert!(
        h.app.settings.main_four,
        "on all four decks nothing switches"
    );
    assert!(!h.app.settings.main_cd);
}
