//! The Next list as drawn: no row number and no score column, a green wash
//! behind each row that ends at the track's score, and headers that do not
//! sort it.

use std::path::PathBuf;

use eframe::egui::{self, Color32, Rect, Shape};
use egui::epaint::ClippedShape;
use fades_library::AnalysisUpdate;

use super::Harness;
use super::cues::{click, frame_with, texts};
use crate::matching::DeckFacts;

/// The source track and two to follow it, all at 128 BPM in the same key.
fn next_list(h: &mut Harness) -> [i64; 3] {
    let ids = h
        .app
        .browser
        .with_lib_value(|lib| {
            let files = ["Ann - Alpha", "Bob - Bravo", "Cid - Charlie"].map(|n| {
                (
                    PathBuf::from(format!("/m/{n}.mp3")),
                    fades_library::FileFacts::default(),
                )
            });
            let ids: Vec<i64> = lib
                .add_read_files(files.into())?
                .into_iter()
                .flatten()
                .collect();
            for &id in &ids {
                let update = AnalysisUpdate {
                    bpm: Some(128.0),
                    musical_key: Some(9),
                    ..AnalysisUpdate::default()
                };
                lib.save_analysis(id, &update)?;
            }
            Ok(ids)
        })
        .unwrap();
    h.app.browser.refresh();
    h.app.browser.open_matching();
    let mut decks = [DeckFacts::default(); 4];
    decks[0] = DeckFacts {
        track: Some(ids[0]),
        playing: true,
        on_air: true,
        bpm: Some(128.0),
    };
    h.app.browser.set_decks(decks, 2);
    h.app.browser.update_matches();
    assert_eq!(h.app.browser.view_ids(), &ids[1..], "best first");
    [ids[0], ids[1], ids[2]]
}

/// The washes painted: each piece's whole row rect (its right edge is
/// where the score lies) and the part it is cut to (its cell).
fn washes(shapes: &[ClippedShape]) -> Vec<(Rect, Rect)> {
    let fill = crate::theme::DARK.score_fill;
    shapes
        .iter()
        .filter_map(|s| match &s.shape {
            Shape::Mesh(m)
                if m.vertices.len() == 4
                    && m.vertices[0].color == Color32::TRANSPARENT
                    && m.vertices[1].color == fill =>
            {
                let rect = Rect::from_min_max(m.vertices[0].pos, m.vertices[2].pos);
                Some((rect, s.clip_rect))
            }
            _ => None,
        })
        .collect()
}

/// The share of its row the wash of the row showing `title` covers, if it
/// has one: from the row's left edge to its last cell's right edge.
fn wash_share(shapes: &[ClippedShape], title: &str) -> Option<f32> {
    let text = texts(shapes)
        .into_iter()
        .find(|(t, _)| t == title)
        .unwrap_or_else(|| panic!("{title} drawn"))
        .1;
    let pieces: Vec<(Rect, Rect)> = washes(shapes)
        .into_iter()
        .filter(|(r, _)| r.y_range().contains(text.center().y))
        .collect();
    let (wash, _) = *pieces.first()?;
    assert!(
        pieces
            .iter()
            .all(|(r, _)| (r.right() - wash.right()).abs() < 0.5),
        "one wash per row, cut to its cells: {pieces:?}"
    );
    let right = pieces
        .iter()
        .map(|(_, clip)| clip.right())
        .fold(0.0, f32::max);
    Some(wash.width() / (right - wash.left()))
}

/// The list as it stands with a deck on `track`: the app's own decks are
/// empty here, and each frame hands those in.
fn follow(h: &mut Harness, track: i64) {
    h.frame();
    let shown = h.app.browser.suggestions.matching.shown_mut();
    shown.expect("the list").source = Some((track, Some(128.0), Some(9)));
}

fn drawn(h: &mut Harness) -> Vec<ClippedShape> {
    h.frame();
    frame_with(h, Vec::new())
}

#[test]
fn the_next_list_washes_its_rows_by_score_and_keeps_its_order() {
    let mut h = Harness::new("next-wash");
    // Tall enough for every row to show whole.
    h.screen.y = 1000.0;
    let ids = next_list(&mut h);
    follow(&mut h, ids[0]);
    let shapes = drawn(&mut h);
    let words: Vec<String> = texts(&shapes).into_iter().map(|(t, _)| t).collect();
    assert!(words.iter().any(|t| t == "Bravo"), "the list is drawn");
    for gone in ["#", "SCORE"] {
        assert!(
            !words
                .iter()
                .any(|t| t.trim_end_matches([' ', '▲', '▼']) == gone),
            "no {gone} header"
        );
    }
    assert!(
        words.iter().any(|t| t == "✨ BPM"),
        "the match columns lead"
    );

    for (title, id) in [("Bravo", ids[1]), ("Charlie", ids[2])] {
        let share = wash_share(&shapes, title).expect("a wash behind each row");
        let score = h.app.browser.wash_score(id).expect("a score") as f32;
        assert!(
            (share - score / 100.0).abs() < 0.01,
            "{title}: the wash ends at the score {score}: {share}"
        );
    }

    // Headers do not sort the suggestions, not even a second click (the
    // decks, empty in the app, give the list its order: by title, a click
    // and a second one would sort it up, then down).
    let title = texts(&shapes)
        .into_iter()
        .find(|(t, _)| t.starts_with("TITLE"))
        .expect("the Title header")
        .1
        .center();
    drawn(&mut h);
    let order = h.app.browser.view_ids().to_vec();
    assert_eq!(order.len(), 3, "{order:?}");
    for _ in 0..2 {
        click(&mut h, title, egui::PointerButton::Primary);
        assert_eq!(h.app.browser.view_ids(), order, "suggestion order");
    }
    let shapes = drawn(&mut h);
    assert!(
        !texts(&shapes)
            .iter()
            .any(|(t, _)| t.contains(['▲', '▼', '△', '▽'])),
        "no sort arrows"
    );

    // A selected row keeps the plain selection fill.
    let at = texts(&shapes)
        .into_iter()
        .find(|(t, _)| t == "Charlie")
        .unwrap()
        .1
        .center();
    click(&mut h, at, egui::PointerButton::Primary);
    let shapes = drawn(&mut h);
    assert_eq!(wash_share(&shapes, "Charlie"), None, "selected: no wash");
    assert!(wash_share(&shapes, "Bravo").is_some());
}

#[test]
fn with_no_deck_to_follow_the_next_list_shows_no_score() {
    let mut h = Harness::new("next-wash-no-deck");
    let ids = next_list(&mut h);
    assert!(h.app.browser.wash_score(ids[1]).is_some());
    h.app.browser.set_decks([DeckFacts::default(); 4], 2);
    let shapes = drawn(&mut h);
    assert_eq!(h.app.browser.view_ids().len(), 3, "the list stays");
    assert_eq!(h.app.browser.wash_score(ids[1]), None);
    assert_eq!(washes(&shapes), []);
}

#[test]
fn other_lists_keep_their_row_number_and_no_wash() {
    let mut h = Harness::new("next-wash-elsewhere");
    next_list(&mut h);
    h.app.browser.toggle_matching();
    let shapes = drawn(&mut h);
    assert!(texts(&shapes).iter().any(|(t, _)| t == "#"), "the # header");
    assert_eq!(washes(&shapes), []);
}

#[test]
#[ignore = "writes a picture; set FADES_NEXT_SHOTS=<dir>"]
fn picture_of_the_next_list() {
    let dir = PathBuf::from(
        fades_formats::env::var_os("FADES_NEXT_SHOTS").expect("FADES_NEXT_SHOTS=<dir>"),
    );
    std::fs::create_dir_all(&dir).unwrap();
    let mut h = Harness::new("next-wash-picture");
    h.textures = Some(crate::test_pictures::Textures::default());
    h.ctx.set_pixels_per_point(2.0);
    next_list(&mut h);
    for _ in 0..10 {
        h.frame();
    }
    // Scores far apart, so the picture shows the wash at several lengths.
    let ids = h.app.browser.view_ids().to_vec();
    follow(&mut h, ids[0]);
    let shown = h.app.browser.suggestions.matching.shown_mut().unwrap();
    for (id, score) in ids.iter().zip([92.0, 61.0, 28.0]) {
        if let Some(cell) = shown.cells.get_mut(id) {
            cell.score = score;
        }
    }
    for _ in 0..3 {
        h.frame();
    }
    super::section_lanes::picture(&mut h)
        .save(dir.join("next-list.png"))
        .unwrap();
}
