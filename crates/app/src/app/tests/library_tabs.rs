//! The buttons on the border between the library's left pane and its list:
//! they cover neither side, fold the pane, and show or hide the cards and,
//! apart, the favorites, as the settings then keep it.

use eframe::egui::{self, Rect};

use super::Harness;
use super::cues::click;
use super::layout::{frame_with_texts, themed};

const SIZES: [egui::Vec2; 2] = [egui::vec2(1440.0, 900.0), egui::vec2(2576.0, 1400.0)];

fn library(name: &str, screen: egui::Vec2) -> Harness {
    let mut h = themed(name);
    h.screen = screen;
    h.tracks(&["One", "Two"]);
    h.app.browser.open_matching();
    settle(&mut h);
    h
}

fn settle(h: &mut Harness) {
    for _ in 0..4 {
        h.frame();
    }
}

fn tabs(h: &Harness) -> [Rect; 3] {
    h.app.browser.drawn.tabs.expect("the border tabs are drawn")
}

fn press(h: &mut Harness, tab: usize) {
    let at = tabs(h)[tab].center();
    click(h, at, egui::PointerButton::Primary);
    settle(h);
}

fn shows(h: &mut Harness, label: &str) -> bool {
    frame_with_texts(h).iter().any(|(text, _)| text == label)
}

fn clear_of_both_panes(h: &Harness) {
    let drawn = h.app.browser.drawn;
    for tab in tabs(h) {
        for content in [drawn.search, drawn.list] {
            let covered = tab.intersect(content).is_positive();
            assert!(!covered, "{tab:?} on {content:?}");
        }
    }
}

#[test]
fn the_three_tabs_stand_apart() {
    for screen in SIZES {
        let h = library("tabs-gap", screen);
        for pair in tabs(&h).windows(2) {
            let gap = pair[1].top() - pair[0].bottom();
            assert!(
                (gap - crate::toolkit::button::TAB_GAP).abs() < 0.5,
                "{screen:?}: {gap}"
            );
        }
    }
}

#[test]
fn the_first_tab_folds_the_left_pane_and_brings_it_back() {
    for screen in SIZES {
        let mut h = library("tabs-fold", screen);
        clear_of_both_panes(&h);
        let (open, list) = (tabs(&h), h.app.browser.drawn.list);
        assert!(open[0].center().x > h.app.browser.drawn.search.right());
        assert!(shows(&mut h, "LIBRARY"));

        press(&mut h, 0);
        assert!(h.app.browser.sources_hidden(), "{screen:?}: folded");
        assert!(h.app.settings.browser_sources_hidden, "and kept");
        assert!(!shows(&mut h, "LIBRARY"));
        clear_of_both_panes(&h);
        let folded = h.app.browser.drawn.list;
        assert!(folded.width() > list.width() + 100.0, "the list widens");
        let tab = tabs(&h)[0];
        assert!((tab.top() - open[0].top()).abs() < 0.5, "the same height");
        assert!(tab.left() < 20.0, "at the left edge: {tab:?}");

        press(&mut h, 0);
        assert!(!h.app.browser.sources_hidden(), "{screen:?}: back");
        assert!(!h.app.settings.browser_sources_hidden);
        assert!(shows(&mut h, "LIBRARY"));
        assert_eq!(tabs(&h), open);
    }
}

/// How many favorites show in the list's column.
fn favorites(h: &mut Harness) -> usize {
    let rows = h.app.browser.drawn.list;
    frame_with_texts(h)
        .iter()
        .filter(|(t, r)| t == "·" && rows.x_range().contains(r.center().x))
        .count()
}

#[test]
fn the_second_tab_hides_and_shows_the_cards_alone() {
    for screen in SIZES {
        let mut h = library("tabs-cards", screen);
        assert!(shows(&mut h, "Stats"), "{screen:?}");
        let before = favorites(&mut h);
        assert!(before > 0, "the favorites show");

        press(&mut h, 1);
        assert_eq!(h.app.settings.match_cards, Some(false));
        assert!(h.app.settings.show_favorites, "the favorites stay");
        assert!(!shows(&mut h, "Stats"), "no cards bar");
        assert_eq!(favorites(&mut h), before);
        clear_of_both_panes(&h);

        let saved = h.app.settings.to_json().expect("settings write");
        let (back, rejected) = crate::prefs::Settings::from_json(&saved);
        assert!(rejected.is_empty(), "{rejected:?}");
        assert_eq!(back.match_cards, Some(false));
        let mut next = library("tabs-cards-next", screen);
        next.app.settings = back;
        settle(&mut next);
        assert!(!shows(&mut next, "Stats"), "as left");

        press(&mut h, 1);
        assert_eq!(h.app.settings.match_cards, Some(true));
        assert!(shows(&mut h, "Stats"));
    }
}

#[test]
fn the_third_tab_hides_and_shows_the_favorites_alone() {
    for screen in SIZES {
        let mut h = library("tabs-favorites", screen);
        let before = favorites(&mut h);
        assert!(before > 0, "{screen:?}: the favorites show");

        press(&mut h, 2);
        assert!(!h.app.settings.show_favorites);
        assert_eq!(h.app.settings.match_cards, None, "the cards stay");
        assert!(shows(&mut h, "Stats"), "the cards bar stays");
        assert!(favorites(&mut h) < before, "no favorites");
        clear_of_both_panes(&h);

        let saved = h.app.settings.to_json().expect("settings write");
        let (back, _) = crate::prefs::Settings::from_json(&saved);
        assert!(!back.show_favorites, "kept");

        press(&mut h, 2);
        assert!(h.app.settings.show_favorites);
        assert_eq!(favorites(&mut h), before);
    }
}

/// A press at `from`, a move to `to` and a release there.
fn drag(h: &mut Harness, from: egui::Pos2, to: egui::Pos2) {
    let button = |pos, pressed| egui::Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    };
    for events in [
        vec![egui::Event::PointerMoved(from)],
        vec![button(from, true)],
        vec![egui::Event::PointerMoved(to)],
        vec![button(to, false)],
    ] {
        let input = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, h.screen)),
            events,
            ..egui::RawInput::default()
        };
        let app = &mut h.app;
        let mut output = h.ctx.run_ui(input, |ui| app.frame(ui));
        output.textures_delta.clear();
    }
    settle(h);
}

#[test]
fn the_border_still_drags_below_the_tabs() {
    let mut h = library("tabs-drag", SIZES[0]);
    let [.., last] = tabs(&h);
    let from = egui::pos2(last.center().x, last.bottom() + 40.0);
    let width = h.app.browser.kept_left_width();
    drag(&mut h, from, from + egui::vec2(60.0, 0.0));
    assert!(h.app.browser.kept_left_width() > width + 30.0);
    assert!(!h.app.browser.sources_hidden());
}

#[test]
fn a_drag_from_a_tab_leaves_the_border_where_it_is() {
    let mut h = library("tabs-no-drag", SIZES[0]);
    let width = h.app.browser.kept_left_width();
    for tab in tabs(&h) {
        let from = tab.center();
        drag(&mut h, from, from + egui::vec2(60.0, 0.0));
        assert!(
            (h.app.browser.kept_left_width() - width).abs() < 0.5,
            "a drag from {tab:?} moved the border"
        );
    }
}

#[test]
fn a_tree_encoder_opens_the_folded_pane_without_forgetting_the_fold() {
    let mut h = library("tabs-peek", SIZES[0]);
    press(&mut h, 0);
    h.app.browser.peek_sources();
    settle(&mut h);
    assert!(shows(&mut h, "LIBRARY"), "open for the encoder");
    assert!(h.app.settings.browser_sources_hidden, "still kept folded");
}

#[test]
fn the_cards_tab_turns_the_default_off_then_on() {
    let mut s = crate::prefs::Settings::default();
    assert_eq!(s.match_cards, None, "shown on a desktop by default");
    s.toggle_cards();
    assert_eq!(s.match_cards, Some(false));
    s.toggle_cards();
    assert_eq!(s.match_cards, Some(true));
}
