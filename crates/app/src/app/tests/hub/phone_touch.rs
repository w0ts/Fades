//! The phone's library under a finger (it scrolls, a tap on a track loads it),
//! the Cards button, PLAY on the main screen and the AB / CD button, at the
//! notch's and the home indicator's insets with the zoom on.

use eframe::egui;

use super::{Harness, PHONES, frame_with_input, phone_of, settle, sized, tablet};
use crate::hub::Slide;

/// The iPhone's safe area as the hub tests use it (left, bottom), in the
/// app's zoomed points.
fn insets() -> (f32, f32) {
    (
        59.0 / crate::phone::PHONE_ZOOM,
        21.0 / crate::phone::PHONE_ZOOM,
    )
}

fn pointer(pos: egui::Pos2, pressed: bool) -> egui::Event {
    egui::Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    }
}

/// One touch event, as the windowing layer sends it with the pointer ones.
fn touch(pos: egui::Pos2, phase: egui::TouchPhase) -> egui::Event {
    egui::Event::Touch {
        device_id: egui::TouchDeviceId(0),
        id: egui::TouchId(1),
        phase,
        pos,
        force: None,
    }
}

fn texts(h: &mut Harness) -> Vec<(String, egui::Rect)> {
    frame_with_input(h, insets(), Vec::new())
}

/// A finger touching at `at`, moving through `path` and lifting at the last
/// point, one frame per step (a touch and the pointer events that go with
/// it, as the app gets them on the phone). Returns the texts of the last
/// frame.
pub(super) fn finger(
    h: &mut Harness,
    at: egui::Pos2,
    path: &[egui::Pos2],
) -> Vec<(String, egui::Rect)> {
    let insets = insets();
    let down = vec![
        touch(at, egui::TouchPhase::Start),
        egui::Event::PointerMoved(at),
        pointer(at, true),
    ];
    frame_with_input(h, insets, down);
    let mut last = at;
    for &to in path {
        let moved = vec![
            touch(to, egui::TouchPhase::Move),
            egui::Event::PointerMoved(to),
        ];
        frame_with_input(h, insets, moved);
        last = to;
    }
    let up = vec![touch(last, egui::TouchPhase::End), pointer(last, false)];
    frame_with_input(h, insets, up);
    texts(h)
}

/// A tap of a finger on the text `label`.
pub(super) fn tap_text(h: &mut Harness, label: &str) {
    let at = place(h, label)
        .unwrap_or_else(|| panic!("no {label} drawn"))
        .center();
    finger(h, at, &[at]);
    settle_with_insets(h);
}

/// A tap of a finger on the Cards icon: the lower half of the island's strip.
fn tap_cards(h: &mut Harness) {
    let at = egui::pos2(insets().0 / 2.0, h.screen.y * 0.75);
    finger(h, at, &[at]);
    settle_with_insets(h);
}

fn settle_with_insets(h: &mut Harness) {
    for _ in 0..3 {
        texts(h);
    }
}

/// The topmost text `label` as the last frame drew it.
pub(super) fn place(h: &mut Harness, label: &str) -> Option<egui::Rect> {
    texts(h)
        .into_iter()
        .filter(|(t, _)| t == label)
        .map(|(_, r)| r)
        .min_by(|a, b| a.top().total_cmp(&b.top()))
}

/// A phone's harness: a fingertip's reach as on iOS (`interact_radius`),
/// and the screen touched once, which egui needs before it lets a list
/// scroll under a finger.
pub(super) fn touched(name: &str, native: egui::Vec2) -> Harness {
    let mut h = phone_of(name, native);
    h.ctx
        .all_styles_mut(|s| s.interaction.interact_radius = 14.0);
    let nowhere = egui::pos2(1.0, 1.0);
    let start = vec![touch(nowhere, egui::TouchPhase::Start)];
    frame_with_input(&mut h, insets(), start);
    let end = vec![touch(nowhere, egui::TouchPhase::End)];
    frame_with_input(&mut h, insets(), end);
    h
}

/// A phone with `count` tracks in its library, the library open (the
/// settings as a new install has them: Cards off).
fn library(name: &str, native: egui::Vec2, count: usize) -> (Harness, Vec<i64>) {
    let mut h = touched(name, native);
    let names: Vec<String> = (0..count).map(|n| format!("Track {n:02}")).collect();
    let names: Vec<&str> = names.iter().map(String::as_str).collect();
    let ids = h.tracks(&names);
    h.app.settings.hub_main = true;
    h.app.hub_slide = Some(Slide::Library);
    settle_with_insets(&mut h);
    settle_with_insets(&mut h);
    (h, ids)
}

/// The titles of the visible rows, top to bottom.
fn visible_titles(h: &mut Harness) -> Vec<String> {
    let mut rows: Vec<(f32, String)> = texts(h)
        .into_iter()
        .filter(|(t, _)| t.starts_with("Track "))
        .map(|(t, r)| (r.top(), t))
        .collect();
    rows.sort_by(|a, b| a.0.total_cmp(&b.0));
    rows.into_iter().map(|(_, t)| t).collect()
}

#[test]
fn a_finger_scrolls_the_phones_library() {
    for (w, high) in PHONES {
        let (mut h, _) = library("phone-scroll", egui::vec2(w, high), 40);
        assert!(h.app.settings.match_cards.is_none(), "the default setting");
        let before = visible_titles(&mut h);
        assert!(!before.is_empty(), "{w}x{high}: no rows drawn");
        let from = place(&mut h, &before[3]).expect("a row").center();
        // Drag up by 120 points in steps.
        let path: Vec<egui::Pos2> = (1..=8)
            .map(|i| from - egui::vec2(0.0, 15.0 * i as f32))
            .collect();
        finger(&mut h, from, &path);
        settle_with_insets(&mut h);
        let after = visible_titles(&mut h);
        assert_ne!(
            before.first(),
            after.first(),
            "{w}x{high}: the list did not scroll ({before:?} -> {after:?})"
        );
    }
}

#[test]
fn a_tap_on_a_track_in_the_phones_library_loads_it_on_deck_a() {
    for (w, high) in PHONES {
        let (mut h, ids) = library("phone-tap", egui::vec2(w, high), 12);
        let tapped = visible_titles(&mut h)[1].clone();
        tap_text(&mut h, &tapped);
        // The track's card opens over the list, with a Load button for deck A.
        settle_with_insets(&mut h);
        // Deck A's target stands at the screen's side, as big letters.
        let load = texts(&mut h)
            .into_iter()
            .filter(|(t, r)| t == "A" && r.height() > 25.0)
            .map(|(_, r)| r.center())
            .next()
            .unwrap_or_else(|| panic!("{w}x{high}: no card to load from"));
        finger(&mut h, load, &[load]);
        h.until("deck A loads the track", |app| {
            app.decks[0].track_id().is_some()
        });
        let n: usize = tapped.trim_start_matches("Track ").parse().unwrap();
        assert_eq!(h.app.decks[0].track_id(), Some(ids[n]));
    }
}

#[test]
fn the_cards_button_hides_the_matching_card_and_the_buttons_over_the_list() {
    for (w, high) in PHONES {
        let (mut h, _) = library("cards-phone", egui::vec2(w, high), 40);
        h.app.browser.open_matching();
        settle_with_insets(&mut h);
        // Hidden at first on a phone: no Stats / deck buttons, a taller list.
        assert!(!h.app.browser.matches_bar_shown());
        assert!(place(&mut h, "Stats").is_none(), "{w}x{high}: bar hidden");
        let rows_hidden = visible_titles(&mut h).len();
        // The track card still opens on a tap: Cards is not the track card.
        assert!(h.app.browser.cards_on());
        tap_cards(&mut h);
        assert_eq!(h.app.settings.match_cards, Some(true));
        assert!(h.app.browser.matches_bar_shown());
        assert!(place(&mut h, "Stats").is_some(), "{w}x{high}: bar shown");
        let rows_shown = visible_titles(&mut h).len();
        assert!(
            rows_shown < rows_hidden,
            "{w}x{high}: the list has {rows_shown} rows with the bar and {rows_hidden} without"
        );
        tap_cards(&mut h);
        assert_eq!(h.app.settings.match_cards, Some(false));
        assert!(place(&mut h, "Stats").is_none());
        assert_eq!(visible_titles(&mut h).len(), rows_hidden);
    }
}

#[test]
fn the_cards_choice_is_remembered_and_old_files_read() {
    let mut s = crate::prefs::Settings::default();
    assert_eq!(s.match_cards, None);
    assert!(s.cards_shown(false), "shown elsewhere by default");
    assert!(!s.cards_shown(true), "hidden on a phone by default");
    s.match_cards = Some(true);
    let (back, rejected) = crate::prefs::Settings::from_json(&s.to_json().unwrap());
    assert!(rejected.is_empty(), "{rejected:?}");
    assert_eq!(back.match_cards, Some(true));
    // The first phone builds called it `track_cards`.
    let (old, rejected) = crate::prefs::Settings::from_json(r#"{"track_cards": true}"#);
    assert!(rejected.is_empty(), "{rejected:?}");
    assert_eq!(old.match_cards, Some(true));
    assert_eq!(crate::prefs::Settings::from_json("{}").0.match_cards, None);
}

#[test]
fn a_tablet_shows_the_matching_card_and_has_no_cards_button() {
    let mut t = tablet("cards-tablet");
    t.app.browser.open_matching();
    t.app.hub_slide = Some(Slide::Library);
    settle(&mut t);
    assert!(t.app.browser.matches_bar_shown());
    assert!(place(&mut t, "Cards").is_none());
    assert!(place(&mut t, "Stats").is_some());
}

/// Deck `deck`'s PLAY button as the last frame drew it on a phone's main.
fn play_of(h: &Harness, deck: usize) -> Option<egui::Rect> {
    h.app.decks[deck].micro_drawn.0
}

#[test]
fn each_deck_on_a_phones_main_has_a_finger_sized_play_button_that_plays() {
    for (w, high) in PHONES {
        let mut h = touched("play-phone", egui::vec2(w, high));
        let ids = h.tracks(&["One", "Two"]);
        h.app.settings.hub_main = true;
        h.app.hub_slide = None;
        h.app.settings.deck_count = 4;
        settle_with_insets(&mut h);
        settle_with_insets(&mut h);
        let bottom = h.screen.y - insets().1;
        for deck in [0, 1] {
            let play = play_of(&h, deck).unwrap_or_else(|| panic!("{w}x{high}: no PLAY on {deck}"));
            let on_screen = play.height() * h.ctx.zoom_factor();
            assert!(
                on_screen >= crate::phone::MIN_TARGET - 0.01,
                "{w}x{high}: PLAY is {on_screen} pt tall"
            );
            assert!(play.bottom() <= bottom + 1.0, "{play:?} under the home bar");
            assert!(play.left() >= insets().0 - 1.0, "{play:?} under the notch");
        }
        assert!(play_of(&h, 2).is_none() && play_of(&h, 3).is_none());
        // A tap plays deck B once its track is loaded.
        h.app.load_from_library(1, ids[1]);
        h.until("deck B loads", |app| {
            app.decks[1].track_id() == Some(ids[1]) && !app.decks[1].is_busy()
        });
        settle_with_insets(&mut h);
        let at = play_of(&h, 1).expect("PLAY").center();
        finger(&mut h, at, &[at]);
        h.until_engine("deck B plays", |state| state.decks[1].playing);
        assert!(!h.app.engine_state().decks[0].playing, "A stays stopped");
        // And pauses it again.
        let at = play_of(&h, 1).expect("PLAY").center();
        finger(&mut h, at, &[at]);
        h.until_engine("deck B pauses", |state| !state.decks[1].playing);
    }
}

#[test]
fn a_tablets_main_and_a_phones_other_screens_have_no_play_button() {
    let mut t = tablet("play-tablet");
    t.app.settings.deck_count = 4;
    t.app.settings.hub_main = true;
    settle(&mut t);
    assert!((0..4).all(|d| play_of(&t, d).is_none()));
    let mut p = phone_of("play-deck-screen", egui::vec2(874.0, 402.0));
    p.app.settings.deck_count = 4;
    p.app.settings.hub_main = true;
    settle(&mut p);
    assert!(play_of(&p, 0).is_some());
    p.app.hub_slide = Some(Slide::Deck(0));
    settle(&mut p);
    assert!(play_of(&p, 0).is_none(), "a deck's own screen is as ever");
}

/// The decks the main screen drew, in order.
fn main_decks(h: &Harness) -> Vec<usize> {
    h.app.drawn_rows[0].decks.iter().map(|(d, ..)| *d).collect()
}

#[test]
fn the_ab_and_cd_buttons_turn_a_phones_main_between_its_two_pairs() {
    for (w, high) in PHONES {
        let mut h = phone_of("pair-phone", egui::vec2(w, high));
        h.app.settings.deck_count = 4;
        h.app.settings.hub_main = true;
        settle_with_insets(&mut h);
        settle_with_insets(&mut h);
        assert_eq!(main_decks(&h), [0, 1]);
        let library = place(&mut h, "Library").expect("Library button");
        for label in ["A/B", "C/D"] {
            let at = place(&mut h, label).unwrap_or_else(|| panic!("{w}x{high}: no {label}"));
            assert!(at.center().x > h.screen.x - 190.0, "in the buttons' column");
            assert!(
                (at.center().x - library.center().x).abs() < 1.0,
                "{at:?} {library:?}"
            );
            assert!(at.bottom() <= h.screen.y - insets().1 + 1.0);
        }
        assert!(
            place(&mut h, "A/B").unwrap().top() < place(&mut h, "C/D").unwrap().top()
                && place(&mut h, "C/D").unwrap().top() < library.top(),
            "A/B, C/D, Library, in that order"
        );
        tap_text(&mut h, "C/D");
        assert!(h.app.settings.main_cd);
        settle_with_insets(&mut h);
        assert_eq!(main_decks(&h), [2, 3], "{w}x{high}: C and D");
        // Their PLAY buttons are there too.
        assert!(play_of(&h, 2).is_some() && play_of(&h, 3).is_some());
        // Remembered.
        let json = h.app.settings.to_json().unwrap();
        let (back, rejected) = crate::prefs::Settings::from_json(&json);
        assert_eq!(rejected.len(), 0);
        assert!(back.main_cd);
        tap_text(&mut h, "A/B");
        settle_with_insets(&mut h);
        assert_eq!(main_decks(&h), [0, 1]);
    }
}

#[test]
fn the_cd_button_needs_more_than_two_decks_and_a_tablet_keeps_its_own() {
    let mut p = phone_of("pair-two", egui::vec2(874.0, 402.0));
    p.app.settings.deck_count = 2;
    p.app.settings.hub_main = true;
    p.app.settings.main_cd = true;
    settle(&mut p);
    assert_eq!(main_decks(&p), [0, 1], "two decks: nothing to turn to");
    let texts = frame_with_input(&mut p, insets(), Vec::new());
    assert!(texts.iter().all(|(t, _)| t != "C/D"));
    let mut t = sized("pair-tablet", egui::vec2(1180.0, 820.0));
    t.app.settings.deck_count = 4;
    t.app.settings.hub_main = true;
    t.app.settings.main_cd = true;
    t.app.settings.main_four = true;
    settle(&mut t);
    let mut shown = main_decks(&t);
    shown.sort_unstable();
    assert_eq!(shown, [0, 1, 2, 3], "the tablet ignores the pair");
    let texts = frame_with_input(&mut t, (0.0, 0.0), Vec::new());
    assert!(texts.iter().all(|(s, _)| s != "A/B" && s != "C/D"));
    assert!(texts.iter().any(|(s, _)| s.ends_with("decks")));
}

#[test]
fn on_a_phones_main_the_two_big_waves_stand_between_the_two_decks() {
    for (w, high) in PHONES {
        let mut h = phone_of("between", egui::vec2(w, high));
        h.app.settings.deck_count = 2;
        h.app.settings.hub_main = true;
        for _ in 0..4 {
            settle_with_insets(&mut h);
        }
        let cards: Vec<_> = h.app.drawn_rows[0]
            .decks
            .iter()
            .map(|(_, r, _)| r.expect("drawn"))
            .collect();
        assert_eq!(cards.len(), 2);
        let gap = cards[1].top() - cards[0].bottom();
        // The waves (both big ones) fill the band between the decks.
        assert!(gap > 40.0, "{w}x{high}: only {gap} between the decks");
        assert!(
            cards[0].top() < 40.0,
            "{w}x{high}: nothing over deck A: {:?}",
            cards[0]
        );
        assert!(
            cards[1].bottom() <= h.screen.y + 1.0,
            "{w}x{high}: {:?}",
            cards[1]
        );
    }
}

/// The top of the text `label` in the phone's right column.
fn in_column(h: &mut Harness, label: &str) -> Option<f32> {
    let edge = h.screen.x - 190.0 - insets().0;
    texts(h)
        .into_iter()
        .find(|(t, r)| t == label && r.min.x > edge)
        .map(|(_, r)| r.top())
}

/// A phone `high` tall, short for its column, with Link and REC in it.
fn short_phone(name: &str, high: f32) -> Harness {
    use crate::features::Feature;
    let mut h = touched(name, egui::vec2(812.0, high));
    h.app.settings.features = h
        .app
        .settings
        .features
        .with(Feature::ExternalSync, true)
        .with(Feature::MixRecorder, true);
    h.app.settings.clock_source_link = true;
    settle_with_insets(&mut h);
    h
}

/// A finger dragged from `from` to `to` in eight steps.
fn drag(h: &mut Harness, from: egui::Pos2, to: egui::Pos2) {
    let steps: Vec<egui::Pos2> = (1..=8).map(|i| from.lerp(to, i as f32 / 8.0)).collect();
    finger(h, from, &steps);
    // Let it come to rest.
    for _ in 0..60 {
        texts(h);
    }
}

#[test]
fn a_finger_scrolls_a_phones_tools_every_time_and_a_drag_on_the_tempo_keeps_it() {
    let mut h = short_phone("column-scroll", 200.0);
    // The tools are on the column's other side.
    h.app.phone_column = crate::app::PhoneColumn::Tools;
    let bpm = h.app.clock_bpm;
    let rest = in_column(&mut h, "AUTO").expect("AUTO");
    let tempo = place(&mut h, "120.00").expect("the tempo box").center();
    // The tools scroll under a finger; the tempo stays at the foot.
    // A finger in the tools, over the tempo at the foot.
    let start = tempo - egui::vec2(0.0, 60.0);
    for round in 0..3 {
        drag(&mut h, start, start - egui::vec2(0.0, 150.0));
        let up = in_column(&mut h, "AUTO").expect("AUTO");
        assert!(
            up < rest - 20.0,
            "round {round}: no scroll up ({rest} -> {up})"
        );
        drag(&mut h, start, start + egui::vec2(0.0, 150.0));
        let down = in_column(&mut h, "AUTO").expect("AUTO");
        assert!(
            (down - rest).abs() < 1.0,
            "round {round}: not back ({rest} -> {down})"
        );
    }
    drag(&mut h, tempo, tempo - egui::vec2(0.0, 150.0));
    assert!(
        (h.app.clock_bpm - bpm).abs() < f64::EPSILON,
        "the tempo moved"
    );
}

#[test]
fn a_phones_preferences_keep_the_column_and_have_no_title_or_done() {
    let mut h = short_phone("prefs-column", 300.0);
    // The tools are on the column's other side.
    h.app.phone_column = crate::app::PhoneColumn::Tools;
    h.app.prefs.open = true;
    settle_with_insets(&mut h);
    let drawn = texts(&mut h);
    assert!(drawn.iter().all(|(t, _)| t != "Done" && t != "Preferences"));
    assert!(in_column(&mut h, "AUTO").is_some(), "the column stays");
}

#[test]
fn a_phones_controllers_page_stays_left_of_the_column() {
    let mut h = short_phone("prefs-controllers", 300.0);
    h.app.prefs.open = true;
    h.app.prefs.show_page(crate::prefs::Page::Controllers);
    settle_with_insets(&mut h);
    let column = h.app.hub_gear.left();
    let drawn = texts(&mut h);
    for name in ["Duplicate", "Restore default", "Delete"] {
        let found = drawn.iter().find(|(t, _)| t == name);
        assert!(found.is_some(), "{name} is drawn");
        if let Some((_, at)) = found {
            assert!(
                at.right() < column,
                "{name} {at:?} reaches the column at {column}"
            );
        }
    }
    assert!(
        drawn.iter().any(|(t, _)| t == "Mapping"),
        "the page is drawn"
    );
}

#[test]
fn a_four_deck_phones_column_shows_its_meters_on_the_pages_side_only() {
    let mut h = touched("four-meters", egui::vec2(874.0, 402.0));
    h.app.settings.deck_count = 4;
    settle_with_insets(&mut h);
    let visible = |h: &mut Harness| {
        let bottom = h.screen.y - insets().1;
        texts(h)
            .into_iter()
            .any(|(t, r)| t == "GPU" && r.bottom() <= bottom)
    };
    assert!(visible(&mut h), "pages: the meters show without a scroll");
    h.app.phone_column = crate::app::PhoneColumn::Tools;
    settle_with_insets(&mut h);
    let shown = texts(&mut h).into_iter().any(|(t, _)| t == "GPU");
    assert!(!shown, "tools: the meters are on the pages side only");
}
