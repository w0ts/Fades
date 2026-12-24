//! The popups through the whole app: Enter and Esc still answer the shared
//! question, and the Tagging page draws with its tabs. A click on a tab is
//! tested with the browser (`browser::retag_page`).

use eframe::egui;

use super::super::quit::Quit;
use super::Harness;
use crate::modal::Ask;

fn ask_to_quit(h: &mut Harness) {
    h.app.quit = Quit::Asking;
    h.app.quit_ask = Some(Ask::yes_no("Quit", "Quit now?", ()));
    h.frame();
    assert!(h.app.quit_ask.is_some(), "the question waits for an answer");
}

#[test]
fn esc_closes_the_shared_question_without_its_answer() {
    let mut h = Harness::new("popup-esc");
    ask_to_quit(&mut h);
    h.press_key(egui::Key::Escape);
    assert!(h.app.quit_ask.is_none());
    h.frame();
    assert_eq!(h.app.quit, Quit::Free, "not quitting");
}

#[test]
fn enter_gives_the_shared_question_its_primary_answer() {
    let mut h = Harness::new("popup-enter");
    ask_to_quit(&mut h);
    h.press_key(egui::Key::Enter);
    assert!(h.app.quit_ask.is_none());
    assert_eq!(h.app.quit, Quit::Confirmed, "Enter: Yes");
}

/// The window minimized, and a close asked for (the Quit item, the taskbar).
fn hidden_close() -> egui::RawInput {
    let mut input = egui::RawInput::default();
    let root = input.viewports.entry(egui::ViewportId::ROOT).or_default();
    root.minimized = Some(true);
    root.events.push(egui::ViewportEvent::Close);
    input
}

fn root_commands(output: &egui::LogicOutput) -> Vec<egui::ViewportCommand> {
    output
        .viewport_commands
        .get(&egui::ViewportId::ROOT)
        .cloned()
        .unwrap_or_default()
}

#[test]
fn a_close_while_hidden_and_playing_asks_with_the_window_back() {
    let mut h = Harness::new("popup-hidden-quit");
    let mut state = fades_engine::EngineState::default();
    state.decks[1].playing = true;
    let app = &mut h.app;
    let output = h
        .ctx
        .run_logic(&hidden_close(), |ctx| app.ask_from_hidden(ctx, &state));
    let commands = root_commands(&output);
    assert!(commands.contains(&egui::ViewportCommand::CancelClose));
    assert!(commands.contains(&egui::ViewportCommand::Minimized(false)));
    assert_eq!(h.app.quit, Quit::Asking);
    h.frame();
    assert!(h.app.quit_ask.is_some(), "the shown window asks");
}

#[test]
fn a_close_while_hidden_and_silent_goes_through() {
    let mut h = Harness::new("popup-hidden-quit-silent");
    let app = &mut h.app;
    let output = h
        .ctx
        .run_logic(&hidden_close(), |ctx| app.guard_hidden_quit(ctx));
    assert!(!root_commands(&output).contains(&egui::ViewportCommand::CancelClose));
    assert_eq!(h.app.quit, Quit::Free);
}

#[test]
fn the_quit_flag_follows_whether_quitting_would_ask() {
    use std::sync::atomic::Ordering;
    let mut h = Harness::new("popup-quit-flag");
    h.frame();
    assert!(
        !h.app.quit_asks.load(Ordering::Relaxed),
        "silent: no question"
    );
    let mut state = fades_engine::EngineState::default();
    state.decks[2].playing = true;
    h.app.note_quit_question(&state);
    assert!(h.app.quit_asks.load(Ordering::Relaxed), "a deck plays");
    h.app.quit = Quit::Confirmed;
    h.app.note_quit_question(&state);
    assert!(!h.app.quit_asks.load(Ordering::Relaxed), "already answered");
}

#[test]
fn the_tagging_page_draws_its_tabs_in_the_app() {
    let mut h = Harness::new("popup-tagging-tabs");
    h.app.browser.open_tagging_page();
    h.frame();
    assert!(h.app.browser.tagging_page_shown());
    assert_eq!(
        h.app.browser.retag_fill_shown(),
        None,
        "no plan until asked"
    );
}

/// A key as the window sends it on a Mac: the key with its place on the
/// keyboard.
fn key_event(key: egui::Key, pressed: bool) -> egui::Event {
    egui::Event::Key {
        key,
        physical_key: Some(key),
        pressed,
        repeat: false,
        modifiers: egui::Modifiers::NONE,
    }
}

/// The key going down with the letter it types.
fn press(key: egui::Key, letter: &str) -> [egui::Event; 2] {
    [key_event(key, true), egui::Event::Text(letter.into())]
}

/// The smartlist editor open with A and R mapped to deck shortcuts, and
/// where its first condition's field select is.
fn editor_with_shortcuts(name: &str) -> (Harness, egui::Pos2) {
    use fades_control::{Action, Input, Interaction, Mapping, MappingSet};
    let key = |k: &str, action| Mapping::new(Input::Key(k.into()), action, Interaction::Trigger);
    let set = MappingSet {
        mappings: vec![
            key("A", Action::Cue { deck: 1 }),
            key(
                "R",
                Action::BeatJump {
                    deck: 0,
                    beats: 4.0,
                },
            ),
        ],
        ..MappingSet::default()
    };
    let mut h = Harness::new(name);
    h.ctx.set_fonts(crate::theme::fonts());
    crate::theme::apply(&h.ctx);
    h.app.controls = Some(crate::controls::Controls::detached_with(set));
    h.frame();
    h.app.browser.open_new_smartlist();
    let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, h.screen);
    let mut shapes = super::cues::frame_with(&mut h, vec![]);
    for _ in 0..3 {
        shapes = super::cues::frame_with(&mut h, vec![]);
    }
    let all = super::cues::text_at(&shapes, "Match all conditions", screen);
    let below = all.first().expect("the editor is open").bottom();
    let field = super::cues::text_at(&shapes, "Title", screen)
        .into_iter()
        .filter(|r| r.top() > below)
        .min_by(|a, b| a.top().total_cmp(&b.top()))
        .expect("the field select");
    (h, field.center())
}

/// Which of `names` the open list paints under the field select at `at`.
fn listed(shapes: &[egui::epaint::ClippedShape], at: egui::Pos2, names: &[&str]) -> Vec<String> {
    let list = egui::Rect::from_min_max(
        egui::pos2(at.x - 40.0, at.y + 10.0),
        egui::pos2(at.x + 200.0, at.y + 500.0),
    );
    names
        .iter()
        .filter(|n| !super::cues::text_at(shapes, n, list).is_empty())
        .map(|n| (*n).to_owned())
        .collect()
}

/// Types "ra" into the field's search in the frames given, then checks the
/// search holds "ra" and the list shows Rating and Bitrate, not Genre.
fn search_finds_rating(name: &str, open: &[egui::Event], frames: &[Vec<egui::Event>]) {
    let (mut h, at) = editor_with_shortcuts(name);
    let shapes = super::cues::frame_with(&mut h, vec![]);
    assert!(
        listed(&shapes, at, &["Genre"]).is_empty(),
        "the list is shut"
    );
    let move_to = egui::Event::PointerMoved(at);
    let button = |pressed| egui::Event::PointerButton {
        pos: at,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    };
    super::cues::frame_with(&mut h, vec![move_to, button(true)]);
    let mut release = vec![button(false)];
    release.extend_from_slice(open);
    super::cues::frame_with(&mut h, release);
    for events in frames {
        super::cues::frame_with(&mut h, events.clone());
    }
    let shapes = super::cues::frame_with(&mut h, vec![]);
    let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, h.screen);
    assert!(
        !super::cues::text_at(&shapes, "ra", screen).is_empty(),
        "{name}: both letters reach the search field"
    );
    assert_eq!(
        listed(&shapes, at, &["Bitrate", "Genre", "Rating"]),
        ["Bitrate", "Rating"],
        "{name}: the list shows what holds \"ra\""
    );
}

#[test]
fn letters_mapped_to_shortcuts_still_type_into_a_list_search() {
    use egui::Key::{A, R};
    let up = |k| vec![key_event(k, false)];
    let both = |k1, l1, k2, l2| [press(k1, l1), press(k2, l2)].concat();
    // One key at a time, each let go before the next.
    search_finds_rating(
        "popup-search-slow",
        &[],
        &[
            vec![],
            press(R, "r").into(),
            up(R),
            press(A, "a").into(),
            up(A),
        ],
    );
    // The second key goes down before the first comes up.
    search_finds_rating(
        "popup-search-rolled",
        &[],
        &[
            vec![],
            press(R, "r").into(),
            [up(R), press(A, "a").into()].concat(),
            up(A),
        ],
    );
    // Both letters in one frame.
    search_finds_rating(
        "popup-search-fast",
        &[],
        &[vec![], both(R, "r", A, "a"), [up(R), up(A)].concat()],
    );
    // R held: its repeats while A is typed.
    let repeat = egui::Event::Key {
        key: R,
        physical_key: Some(R),
        pressed: true,
        repeat: true,
        modifiers: egui::Modifiers::NONE,
    };
    search_finds_rating(
        "popup-search-held",
        &[],
        &[
            vec![],
            press(R, "r").into(),
            vec![repeat.clone()],
            [vec![repeat], press(A, "a").into()].concat(),
            up(R),
            up(A),
        ],
    );
    // The first letter in the frame the list opens.
    search_finds_rating(
        "popup-search-at-open",
        &press(R, "r"),
        &[[up(R), press(A, "a").into()].concat(), up(A)],
    );
    // Both letters in the frame the list opens.
    search_finds_rating(
        "popup-search-both-at-open",
        &both(R, "r", A, "a"),
        &[[up(R), up(A)].concat()],
    );
}

// One Esc closes one layer, the topmost: a menu, then the popup under it,
// then Preferences (`escape`).

/// Whether the mixer's right-click panel is drawn.
fn mixer_panel_open(h: &mut Harness) -> bool {
    let shapes = super::cues::frame_with(h, vec![]);
    let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, h.screen);
    !super::cues::text_at(&shapes, "2 FX units", screen).is_empty()
}

/// The app with the mixer's right-click panel open, then Preferences (in
/// a test they are drawn inside the main window, over the mixer).
fn panel_over_preferences(name: &str) -> Harness {
    let mut h = super::layout::themed(name);
    h.frame();
    h.frame();
    let card = h.app.drawn_rows[0].mixer.expect("the mixer was drawn").card;
    let margin = card.left_top() + egui::vec2(4.0, 4.0);
    super::cues::click(&mut h, margin, egui::PointerButton::Secondary);
    h.app.prefs.open = true;
    assert!(mixer_panel_open(&mut h), "the panel opens");
    assert!(h.app.prefs.open);
    h
}

#[test]
fn esc_closes_the_menu_first_and_preferences_next() {
    let mut h = panel_over_preferences("esc-menu-then-prefs");
    h.press_key(egui::Key::Escape);
    assert!(!mixer_panel_open(&mut h), "the menu closes");
    assert!(h.app.prefs.open, "Preferences stay for the next Esc");
    h.press_key(egui::Key::Escape);
    assert!(!h.app.prefs.open, "the second Esc closes Preferences");
}

#[test]
fn esc_closes_preferences_when_nothing_else_is_open() {
    let mut h = Harness::new("esc-prefs");
    h.app.prefs.open = true;
    h.frame();
    h.frame();
    assert!(h.app.prefs.open);
    h.press_key(egui::Key::Escape);
    assert!(!h.app.prefs.open);
}

#[test]
fn esc_closes_the_question_first_and_preferences_next() {
    let mut h = Harness::new("esc-question-then-prefs");
    h.app.prefs.open = true;
    h.frame();
    ask_to_quit(&mut h);
    h.press_key(egui::Key::Escape);
    assert!(h.app.quit_ask.is_none(), "the question closes");
    assert!(h.app.prefs.open, "Preferences stay");
    h.frame();
    assert_eq!(h.app.quit, Quit::Free);
    h.press_key(egui::Key::Escape);
    assert!(!h.app.prefs.open, "then Preferences close");
}

#[test]
fn esc_closes_a_popup_s_open_list_before_the_popup() {
    let (mut h, at) = editor_with_shortcuts("esc-list-then-editor");
    let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, h.screen);
    let editor_open = |h: &mut Harness| {
        let shapes = super::cues::frame_with(h, vec![]);
        !super::cues::text_at(&shapes, "Match all conditions", screen).is_empty()
    };
    let button = |pressed| egui::Event::PointerButton {
        pos: at,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    };
    super::cues::frame_with(&mut h, vec![egui::Event::PointerMoved(at), button(true)]);
    super::cues::frame_with(&mut h, vec![button(false)]);
    let shapes = super::cues::frame_with(&mut h, vec![]);
    assert_eq!(listed(&shapes, at, &["Genre"]), ["Genre"], "the list opens");

    h.press_key(egui::Key::Escape);
    let shapes = super::cues::frame_with(&mut h, vec![]);
    assert!(
        listed(&shapes, at, &["Genre"]).is_empty(),
        "the list closes"
    );
    assert!(editor_open(&mut h), "the editor stays for the next Esc");
    h.press_key(egui::Key::Escape);
    assert!(!editor_open(&mut h), "the second Esc closes the editor");
}

#[test]
fn esc_in_learn_mode_leaves_it_and_preferences_stay() {
    let mut h = Harness::new("esc-learn-prefs");
    h.app.prefs.open = true;
    h.app
        .controls
        .as_mut()
        .expect("the app's controls")
        .set_learning(true);
    h.frame();
    h.tap_key(egui::Key::Escape);
    assert!(
        !h.app
            .controls
            .as_ref()
            .is_some_and(crate::controls::Controls::learning),
        "Esc leaves learn mode"
    );
    assert!(h.app.prefs.open, "and nothing else");
}

/// A sampler that can play as a controller was plugged in.
fn sampler_plugged(name: &str) -> Harness {
    let mut h = Harness::new(name);
    let mut controls = crate::controls::Controls::detached();
    controls.wait_for_setup("SP-404MKII");
    h.app.controls = Some(controls);
    h
}

/// One pass with the question about it alone, after `key`.
fn asked(h: &mut Harness, key: Option<egui::Key>) {
    let mut input = egui::RawInput::default();
    input.events.extend(key.map(|key| egui::Event::Key {
        key,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers: egui::Modifiers::NONE,
    }));
    let ctx = h.ctx.clone();
    let output = ctx.run_ui(input, |ui| h.app.offer_setup(ui.ctx()));
    h.keep_textures(output.textures_delta);
}

fn waits(h: &Harness) -> bool {
    let controls = h.app.controls.as_ref().unwrap();
    controls.setup_offer().is_some()
}

#[test]
fn a_sampler_is_set_up_with_its_sound_after_a_yes() {
    let mut h = sampler_plugged("sampler-yes");
    asked(&mut h, None);
    asked(&mut h, Some(egui::Key::Enter));
    assert!(waits(&h), "not asked before its sound card is there");
    h.app.audio_offer.devices = vec!["SP-404MKII-OUT".to_owned()];
    asked(&mut h, None);
    assert!(waits(&h), "nothing happens by itself");
    asked(&mut h, Some(egui::Key::Enter));
    assert!(!waits(&h));
    let s = &h.app.settings;
    assert_eq!(s.device.as_deref(), Some("SP-404MKII-OUT"));
    assert!(s.external_mixer.on);
    assert_eq!(s.external_mixer.decks[..2], [Some((0, 1)), Some((2, 3))]);
    assert!(h.app.controls.as_ref().unwrap().set.has_port("SP-404MKII"));
}

#[test]
fn a_sampler_stays_a_sampler_after_a_no() {
    let mut h = sampler_plugged("sampler-no");
    h.app.audio_offer.devices = vec!["SP-404MKII-OUT".to_owned()];
    let before = h.app.settings.device.clone();
    asked(&mut h, None);
    asked(&mut h, Some(egui::Key::Escape));
    assert!(!waits(&h));
    assert_eq!(h.app.settings.device, before);
    assert!(!h.app.controls.as_ref().unwrap().set.has_port("SP-404MKII"));
}
