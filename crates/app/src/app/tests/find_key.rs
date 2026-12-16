//! Cmd+F (Ctrl+F off macOS) puts the keyboard in the library's search box;
//! Esc lets go of it, and the next Esc leaves full screen.

use eframe::egui::{self, Key, Modifiers};

use super::Harness;
use super::layout::themed;
use crate::app::notch::Notch;
use crate::escape::{Layer, last_went_to};

fn press(h: &mut Harness, key: Key, modifiers: Modifiers) {
    let input = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, h.screen)),
        events: vec![egui::Event::Key {
            key,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers,
        }],
        ..egui::RawInput::default()
    };
    let app = &mut h.app;
    let mut output = h.ctx.run_ui(input, |ui| app.frame(ui));
    output.textures_delta.clear();
}

/// The system's own modifier, as egui reports it.
fn command() -> Modifiers {
    if cfg!(target_os = "macos") {
        Modifiers::MAC_CMD | Modifiers::COMMAND
    } else {
        Modifiers::CTRL | Modifiers::COMMAND
    }
}

#[test]
fn the_key_takes_the_search_box_and_esc_lets_go_then_leaves_full_screen() {
    let mut h = themed("find-key");
    let notch = Notch::of_screen(1200.0, (507.5, 507.5), 32.0).expect("a housing");
    h.app.full_screen.cover_for_test(notch);
    h.frame();
    assert!(!h.ctx.text_edit_focused());
    press(&mut h, Key::F, command());
    assert!(h.ctx.text_edit_focused(), "the search box has the keyboard");
    press(&mut h, Key::Escape, Modifiers::NONE);
    assert_eq!(last_went_to(&h.ctx), Some(Layer::Editing), "the box's own");
    assert!(!h.ctx.text_edit_focused(), "let go");
    h.frame();
    press(&mut h, Key::Escape, Modifiers::NONE);
    assert_eq!(last_went_to(&h.ctx), Some(Layer::FullScreen));
}

#[test]
fn it_opens_a_folded_left_pane() {
    let mut h = themed("find-key-folded");
    h.app.browser.set_sources_hidden(true);
    h.frame();
    press(&mut h, Key::F, command());
    assert!(!h.app.browser.sources_hidden());
    assert!(h.ctx.text_edit_focused());
}

#[test]
fn f_alone_and_a_dialog_leave_it() {
    let mut h = themed("find-key-not");
    h.frame();
    press(&mut h, Key::F, Modifiers::NONE);
    assert!(!h.ctx.text_edit_focused(), "F alone");
    h.app.request_set_toggle();
    h.frame();
    press(&mut h, Key::F, command());
    h.frame();
    assert!(!h.ctx.text_edit_focused(), "under a question");
}
