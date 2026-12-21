//! The Digitone II deck's editor in the app: its button shows on a
//! Digitone II deck only and opens once the box's sound comes in; the
//! editor stays while its popup is closed and goes with the deck or its
//! box; Esc closes the editor's own windows before the popup; the keys go
//! to the editor while the pointer is over it. The editor is the whole
//! editor on a saved kit (`dn2::editor::offline`): no DN2, no USB, no MIDI.

use eframe::egui;

use super::Harness;
use crate::deck_view::DeckEvent;
use crate::dn2::{Link, Runtime, editor_rules};
use crate::status::DeckType;

/// A frame whose accessibility tree is read: the labels drawn, each with
/// whether it can be pressed.
fn labels(h: &mut Harness) -> Vec<(String, bool)> {
    h.ctx.enable_accesskit();
    let mut out = vec![0.0; 2 * 512];
    h.renderer.render(&mut out, 2, None);
    let input = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, h.screen)),
        ..egui::RawInput::default()
    };
    let app = &mut h.app;
    let mut output = h.ctx.run_ui(input, |ui| app.frame(ui));
    output.textures_delta.clear();
    let update = output
        .platform_output
        .accesskit_update
        .expect("the accessibility tree");
    update
        .nodes
        .iter()
        .filter_map(|(_, n)| Some((n.label()?.to_owned(), !n.is_disabled())))
        .collect()
}

fn editor_buttons(h: &mut Harness) -> Vec<bool> {
    labels(h)
        .into_iter()
        .filter(|(label, _)| label == "Editor")
        .map(|(_, enabled)| enabled)
        .collect()
}

/// A DN2 on deck 0, its sound in.
fn playing(name: &str) -> Harness {
    let mut h = Harness::new(name);
    h.app.dn2 = Runtime::detached(true);
    let state = h.app.engine_state();
    h.app.set_deck_type(0, DeckType::Overbridge, &state);
    h.frame();
    h.app.dn2.links[0] = Link::Playing;
    h.frame();
    h
}

fn open(h: &mut Harness) {
    h.app
        .handle_deck_events(vec![DeckEvent::OverbridgeEditor(0)]);
    h.frame();
}

/// The popup's place on the screen.
fn popup_rect(h: &Harness) -> egui::Rect {
    h.ctx
        .memory(|m| m.area_rect(egui::Id::unique(("fades-popup", "dn2-editor"))))
        .expect("the editor's popup shows")
}

fn events(h: &mut Harness, events: Vec<egui::Event>) {
    let input = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, h.screen)),
        events,
        ..egui::RawInput::default()
    };
    let app = &mut h.app;
    let mut output = h.ctx.run_ui(input, |ui| app.frame(ui));
    output.textures_delta.clear();
}

fn key(key: egui::Key, modifiers: egui::Modifiers) -> Vec<egui::Event> {
    [true, false]
        .map(|pressed| egui::Event::Key {
            key,
            physical_key: None,
            pressed,
            repeat: false,
            modifiers,
        })
        .to_vec()
}

#[test]
fn the_editor_button_shows_on_a_digitone_ii_deck_only_and_waits_for_its_sound() {
    let mut h = Harness::new("dn2-editor-button");
    h.app.dn2 = Runtime::detached_with(&["Digitone II", "Syntakt"]);
    let state = h.app.engine_state();
    h.app.set_deck_type(0, DeckType::Overbridge, &state);
    let state = h.app.engine_state();
    h.app.set_deck_type(1, DeckType::Overbridge, &state);
    h.frame();
    assert_eq!(
        editor_buttons(&mut h),
        [false],
        "one button, the Digitone II's, waiting for its sound"
    );
    h.app.dn2.links[0] = Link::Playing;
    h.app.dn2.links[1] = Link::Playing;
    h.frame();
    assert_eq!(editor_buttons(&mut h), [true], "never on the Syntakt deck");
    // What a click on the Syntakt deck's would send, were it there.
    h.app
        .handle_deck_events(vec![DeckEvent::OverbridgeEditor(1)]);
    h.frame();
    assert!(!h.app.dn2_editor.is_open());
}

#[test]
fn the_editor_stays_while_closed_and_goes_with_its_deck_or_its_box() {
    let mut h = playing("dn2-editor-keep");
    open(&mut h);
    assert!(h.app.dn2_editor.is_open());
    assert!(
        h.app.dn2_editor.is_built(),
        "the box plays: the editor is drawn"
    );
    popup_rect(&h);

    events(&mut h, key(egui::Key::Escape, egui::Modifiers::NONE));
    assert!(!h.app.dn2_editor.is_open(), "Esc closes the popup");
    assert!(
        h.app.dn2_editor.is_built(),
        "the editor stays for the next time"
    );

    // The sound goes away for a while: the editor rests, its popup stays.
    open(&mut h);
    h.app.dn2.links[0] = Link::Starting(String::new());
    h.frame();
    assert!(h.app.dn2_editor.is_open());
    assert!(!h.app.dn2_editor.is_built());
    h.app.dn2.links[0] = Link::Playing;
    h.frame();
    assert!(h.app.dn2_editor.is_built(), "back with the sound");

    let state = h.app.engine_state();
    h.app.set_deck_type(0, DeckType::Track, &state);
    h.frame();
    assert!(!h.app.dn2_editor.is_open(), "no longer a DN2 deck");
    assert!(!h.app.dn2_editor.is_built());
    assert_eq!(h.app.dn2_editor.deck(), None);
}

#[test]
fn another_box_on_the_deck_drops_the_editor() {
    let mut h = Harness::new("dn2-editor-box");
    h.app.dn2 = Runtime::detached_with(&["Digitone II", "Syntakt"]);
    let state = h.app.engine_state();
    h.app.set_deck_type(0, DeckType::Overbridge, &state);
    h.frame();
    h.app.dn2.links[0] = Link::Playing;
    h.frame();
    open(&mut h);
    assert!(h.app.dn2_editor.is_built());
    let syntakt = h.app.decks[0]
        .dn2
        .look
        .as_ref()
        .and_then(|l| l.boxes.iter().find(|b| !b.is_digitone_ii()).cloned())
        .expect("the Syntakt is listed");
    h.app.handle_deck_events(vec![DeckEvent::OverbridgeBox {
        deck: 0,
        id: syntakt,
    }]);
    h.frame();
    assert!(!h.app.dn2_editor.is_open());
    assert!(!h.app.dn2_editor.is_built());
}

#[test]
fn esc_closes_the_editor_s_window_first_and_its_keys_stay_with_it() {
    let mut h = playing("dn2-editor-keys");
    open(&mut h);
    h.frame();
    let over = popup_rect(&h).center();
    events(&mut h, vec![egui::Event::PointerMoved(over)]);
    h.frame();
    assert!(
        editor_rules::has_keys(&h.ctx),
        "the pointer over the editor: Fades leaves it the keys"
    );

    // The editor's settings, by its own keys, above the popup.
    events(&mut h, key(egui::Key::Comma, egui::Modifiers::COMMAND));
    h.frame();
    assert_eq!(h.app.dn2_editor.windows(), 1, "the editor's settings show");

    events(&mut h, key(egui::Key::Escape, egui::Modifiers::NONE));
    h.frame();
    h.frame();
    assert!(
        h.app.dn2_editor.is_open(),
        "Esc closed the editor's window only"
    );
    assert_eq!(h.app.dn2_editor.windows(), 0);

    events(&mut h, key(egui::Key::Escape, egui::Modifiers::NONE));
    assert!(!h.app.dn2_editor.is_open(), "the next Esc closes the popup");
    h.frame();
    assert!(
        !editor_rules::has_keys(&h.ctx),
        "closed: the keys are Fades' again"
    );
}
