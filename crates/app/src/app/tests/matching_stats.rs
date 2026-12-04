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
    let output = h.ctx.run_ui(input, |ui| app.frame(ui));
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
    let next = *find(&list, tr("✨  Next")).expect("the pane's Next entry");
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
