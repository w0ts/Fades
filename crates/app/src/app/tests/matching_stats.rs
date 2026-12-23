//! Next's Stats through the whole app: the Stats button shows them under
//! the card in place of the matched list, not in a window of their own, and
//! shows the list again.

use std::borrow::Cow;

use eframe::egui;

use super::Harness;
use crate::i18n::tr;

/// The windows shown, as egui keeps them.
fn windows(h: &Harness) -> usize {
    h.ctx.memory(|m| {
        m.areas()
            .visible_layer_ids()
            .iter()
            .filter(|layer| layer.order == egui::Order::Middle)
            .count()
    })
}

/// One frame, and where each text it paints starts.
fn painted(h: &mut Harness) -> Vec<(String, egui::Pos2)> {
    h.frame();
    let input = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, h.screen)),
        ..egui::RawInput::default()
    };
    let app = &mut h.app;
    let mut output = h.ctx.run_ui(input, |ui| app.frame(ui));
    output.textures_delta.clear();
    let mut texts = Vec::new();
    for clipped in &output.shapes {
        texts_of(&clipped.shape, &mut texts);
    }
    texts
}

fn texts_of(shape: &egui::Shape, texts: &mut Vec<(String, egui::Pos2)>) {
    match shape {
        egui::Shape::Text(text) => texts.push((text.galley.text().to_owned(), text.pos)),
        egui::Shape::Vec(shapes) => shapes.iter().for_each(|s| texts_of(s, texts)),
        _ => {}
    }
}

fn find<'a>(texts: &'a [(String, egui::Pos2)], text: &str) -> Option<&'a egui::Pos2> {
    texts.iter().find(|(t, _)| t == text).map(|(_, at)| at)
}

#[test]
fn the_stats_button_shows_the_stats_under_the_card_in_place_of_the_list() {
    let mut h = Harness::new("matching-stats");
    h.tracks(&["Alpha", "Beta"]);
    h.app.browser.open_matching();
    let list = painted(&mut h);
    let next = *find(&list, tr("Next")).expect("the pane's Next entry");
    let button = *find(&list, tr("Stats")).expect("the card's Stats button");
    assert!(button.x > next.x, "in the browser pane");
    assert!(find(&list, "Alpha").is_some(), "the matched list");
    assert!(find(&list, "Auto-pick").is_none());
    let before = windows(&h);

    h.app.browser.suggestions.matching.toggle_stats();
    assert!(h.app.browser.stats_page_open());
    let page = painted(&mut h);
    let button = *find(&page, tr("Stats")).expect("the card stays");
    let content = *find(&page, "Auto-pick").expect("the stats are drawn");
    assert!(content.y > button.y, "below the card");
    assert!(find(&page, "Alpha").is_none(), "in place of the list");
    // The id egui gives a window titled "Matching Stats".
    let named = Some(Cow::Borrowed(tr("Matching Stats")));
    let window = egui::LayerId::new(egui::Order::Middle, egui::Id::unique(named));
    assert!(!h.ctx.memory(|m| m.areas().is_visible(&window)));
    assert_eq!(windows(&h), before, "no window of its own");

    h.app.browser.suggestions.matching.toggle_stats();
    let back = painted(&mut h);
    assert!(find(&back, "Alpha").is_some(), "the button again: the list");
    assert!(find(&back, "Auto-pick").is_none());
    assert!(h.app.browser.matching(), "Next stays");
}

#[test]
fn next_leaves_out_the_tracks_played_since_the_start() {
    let mut h = Harness::new("next-played");
    h.tracks(&["Alpha", "Beta"]);
    h.app.browser.open_matching();
    let list = painted(&mut h);
    assert!(find(&list, "Alpha").is_some() && find(&list, "Beta").is_some());
    let alpha = h.app.browser.library().unwrap().tracks().unwrap()[0].id;
    let name = h.app.browser.library().unwrap().tracks().unwrap()[0]
        .title
        .clone();

    h.app.browser.mark_played(alpha);
    let list = painted(&mut h);
    assert!(find(&list, &name).is_none(), "{name} was played");
    assert!(h.app.browser.matching(), "Next stays");
}

#[test]
fn next_with_no_deck_followed_draws_200_random_tracks_anew_each_time_it_opens() {
    let mut h = Harness::new("next-random");
    let names: Vec<String> = (0..230).map(|n| format!("T{n:03}")).collect();
    let names: Vec<&str> = names.iter().map(String::as_str).collect();
    h.tracks(&names);
    h.app.browser.open_matching();
    h.frame();
    h.app.browser.update_matches();
    let first = h.app.browser.view_ids().to_vec();
    assert_eq!(first.len(), 200, "200 tracks of 230");
    h.app.browser.update_matches();
    assert_eq!(h.app.browser.view_ids(), first, "kept while it stays open");

    h.app.browser.toggle_matching();
    h.app.browser.toggle_matching();
    h.app.browser.update_matches();
    let second = h.app.browser.view_ids().to_vec();
    assert_eq!(second.len(), 200);
    assert_ne!(second, first, "a new draw at each opening");
}

#[test]
fn next_goes_back_to_the_top_of_its_list_when_its_matches_change() {
    let mut h = Harness::new("next-top");
    h.tracks(&["Alpha", "Beta"]);
    h.app.browser.open_matching();
    h.frame();
    let first = h.app.browser.library().unwrap().tracks().unwrap()[0].id;
    let playing = crate::matching::DeckFacts {
        track: Some(first),
        playing: true,
        on_air: true,
        bpm: Some(120.0),
    };
    let mut decks = [crate::matching::DeckFacts::default(); 4];
    decks[0] = playing;
    h.app.browser.set_decks(decks, 2);
    h.app.browser.update_matches();
    assert!(
        h.app.browser.scroll_to_top_asked(),
        "new matches: back to the top"
    );
    // The same track a little faster: new matches, the list stays put.
    let mut faster = decks;
    faster[0].bpm = Some(121.0);
    h.app.browser.set_decks(faster, 2);
    h.app.browser.update_matches();
    assert!(
        !h.app.browser.scroll_to_top_asked(),
        "a tempo change keeps the list where it is"
    );
}

/// The texts of one frame with their angle and the rect they are clipped to.
fn painted_clipped(h: &mut Harness) -> Vec<(String, egui::Pos2, f32, egui::Rect)> {
    h.frame();
    let input = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, h.screen)),
        ..egui::RawInput::default()
    };
    let app = &mut h.app;
    let mut output = h.ctx.run_ui(input, |ui| app.frame(ui));
    output.textures_delta.clear();
    let mut texts = Vec::new();
    for clipped in &output.shapes {
        let mut shapes = vec![&clipped.shape];
        while let Some(shape) = shapes.pop() {
            match shape {
                egui::Shape::Text(t) => texts.push((
                    t.galley.text().to_owned(),
                    t.pos,
                    t.angle,
                    clipped.clip_rect,
                )),
                egui::Shape::Vec(inner) => shapes.extend(inner),
                _ => {}
            }
        }
    }
    texts
}

#[test]
fn the_correlation_map_fits_the_page_across_and_down() {
    for screen in [egui::vec2(2340.0, 970.0), egui::vec2(1500.0, 900.0)] {
        let mut h = Harness::new("correlation-fit");
        h.screen = screen;
        h.tracks(&["Alpha", "Beta"]);
        // The browser over the whole window.
        h.app.settings.micro_decks_with_browser = false;
        h.app.show_browser_maximized(true);
        h.app.browser.open_matching();
        h.app.browser.suggestions.matching.toggle_stats();
        let texts = painted_clipped(&mut h);
        // The slanted column labels, one per cell, left to right, 6 points
        // over the cells.
        let mut columns: Vec<egui::Pos2> = texts
            .iter()
            .filter(|(_, _, angle, _)| *angle != 0.0)
            .map(|(_, at, _, _)| *at)
            .collect();
        columns.sort_by(|a, b| a.x.total_cmp(&b.x));
        let count = fades_library::matching::stats::numeric_dims().len();
        assert_eq!(columns.len(), count, "{screen:?}: a label per column");
        let cell = columns[1].x - columns[0].x;
        // The page the map is on: where the section's caption is clipped.
        let (_, _, _, page) = texts
            .iter()
            .find(|(text, ..)| text.starts_with("CORRELATION"))
            .expect("the map's caption");
        let right = columns[count - 1].x + cell / 2.0;
        let bottom = columns[0].y + 6.0 + cell * count as f32;

        assert!(right <= page.right(), "{screen:?}: cell {cell} too wide");
        assert!(
            bottom <= page.bottom(),
            "{screen:?}: cell {cell}, the map ends at {bottom}, under the page"
        );
        assert!(cell >= 10.0, "{screen:?}: cell {cell} under the minimum");
    }
}

/// A click on Next while it shows keeps it showing (a new draw, the User,
/// 2026-12-23), where it used to go back to the list it came from.
#[test]
fn a_click_on_the_next_it_shows_keeps_it_and_draws_again() {
    let mut h = Harness::new("next-draws-again");
    h.tracks(&["Alpha", "Beta", "Gamma"]);
    h.app.browser.open_matching();
    let list = painted(&mut h);
    let next = *find(&list, tr("Next")).expect("the pane's Next entry");
    super::cues::click(
        &mut h,
        next + egui::vec2(4.0, 4.0),
        egui::PointerButton::Primary,
    );
    h.frame();
    assert!(h.app.browser.matching(), "Next still shows");
}
