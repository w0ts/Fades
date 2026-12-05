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
