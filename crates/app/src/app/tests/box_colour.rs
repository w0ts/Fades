//! An Overbridge deck shows the Elektron mark as its cover and takes the
//! colour of its box's FUNC button (`theme::func_colour`); a box without
//! one keeps the deck's own colour, and a track deck is unchanged.

use eframe::egui::{Color32, Shape, epaint::ClippedShape, vec2};

use super::Harness;
use super::cues::frame_with;
use crate::dn2::Runtime;
use crate::status::DeckType;
use crate::theme::{self, DECKS, DIGITONE_II_FUNC};

/// Deck A plays the box `name`; deck B is a track deck.
fn box_deck(name: &str, test: &str) -> Harness {
    let mut h = Harness::new(test);
    h.screen = vec2(1800.0, 1300.0);
    h.app.dn2 = Runtime::detached_with(&[name]);
    let state = h.app.engine_state();
    h.app.set_deck_type(0, DeckType::Overbridge, &state);
    // The deck learns its box in one frame; the theme takes its colour at
    // the start of the next.
    h.frame();
    h.frame();
    h
}

/// The mark's wedge in `ink`: a filled triangle with a level foot and its
/// tip above the foot's right end.
fn wedges(shapes: &[ClippedShape], ink: Color32) -> usize {
    fn walk(shape: &Shape, ink: Color32, found: &mut usize) {
        match shape {
            Shape::Vec(all) => all.iter().for_each(|s| walk(s, ink, found)),
            Shape::Path(p) if p.closed && p.points.len() == 3 && p.fill == ink => {
                let [tip, right, left] = [p.points[0], p.points[1], p.points[2]];
                let level = (right.y - left.y).abs() < 1e-3;
                if level && tip.y < right.y && left.x < right.x && tip.x > right.x {
                    *found += 1;
                }
            }
            _ => {}
        }
    }
    let mut found = 0;
    for s in shapes {
        walk(&s.shape, ink, &mut found);
    }
    found
}

#[test]
fn a_digitone_ii_deck_shows_the_mark_in_its_box_s_teal() {
    let mut h = box_deck("Digitone II", "box-colour-dn2");
    let shapes = frame_with(&mut h, Vec::new());
    let t = theme::get(&h.ctx);
    assert_eq!(t.deck(0), DIGITONE_II_FUNC, "the box's colour");
    assert_eq!(t.deck(1), DECKS[1], "a track deck keeps its own");
    let (_, ink) = crate::covers::wash_colours(DIGITONE_II_FUNC);
    assert_eq!(wedges(&shapes, ink), 1, "the mark is the cover");
}

#[test]
fn a_box_without_a_colour_of_its_own_keeps_the_deck_s_colour() {
    let mut h = box_deck("Digitakt II", "box-colour-dt2");
    let shapes = frame_with(&mut h, Vec::new());
    let t = theme::get(&h.ctx);
    assert_eq!(t.deck(0), DECKS[0]);
    let (_, ink) = crate::covers::wash_colours(DECKS[0]);
    assert_eq!(wedges(&shapes, ink), 1, "the mark all the same");

    let state = h.app.engine_state();
    h.app.set_deck_type(0, DeckType::Track, &state);
    let shapes = frame_with(&mut h, Vec::new());
    assert_eq!(wedges(&shapes, ink), 0, "a track deck has no mark");
}

#[test]
fn a_deck_that_leaves_its_box_takes_its_own_colour_back() {
    let mut h = box_deck("Syntakt", "box-colour-back");
    assert_eq!(theme::get(&h.ctx).deck(0), theme::SYNTAKT_FUNC);
    let state = h.app.engine_state();
    h.app.set_deck_type(0, DeckType::Track, &state);
    h.frame();
    h.frame();
    assert_eq!(theme::get(&h.ctx).deck(0), DECKS[0]);
}

/// The box's state shows whole on its own line under the deck's buttons
/// (the User, 2026-12-23: it was cut beside them).
#[test]
fn the_box_s_state_shows_whole_under_its_buttons() {
    let mut h = box_deck("Digitone II", "dn2-state-line");
    let said = "Asking the DN2 for its USB mode...";
    h.app.dn2.links[0] = crate::dn2::Link::Starting(said.to_owned());
    let shapes = frame_with(&mut h, Vec::new());
    let texts = super::cues::texts(&shapes);
    let at = |t: &str| {
        texts
            .iter()
            .find(|(s, _)| s == t)
            .unwrap_or_else(|| panic!("{t} is not drawn whole: {texts:?}"))
            .1
    };
    let state = at(said);
    let sync = at("SYNC");
    assert!(state.min.y >= sync.max.y, "under the buttons");
}
