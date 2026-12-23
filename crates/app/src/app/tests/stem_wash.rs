//! The stems' controls on the big view above the decks: each deck's block
//! of controls sits on its own colour, dimmed, so the four blocks read
//! apart; the controls stay where they were, and learn mode greys the
//! tint with everything else.

use eframe::egui::{Rect, Shape, epaint::ClippedShape};
use fades_control::Action;

use super::Harness;
use super::cues::frame_with;
use super::learn_mode::{controls, learning};
use crate::deck_view::{BigView, DeckSize, StemPlace, WaveAbove};

/// Four decks with stems, both rows' lanes above the decks with their
/// controls there, learn mode on (it names every control where it is drawn). `name`
/// is the test's own data folder: tests run side by side.
fn four_decks_with_lanes_above(name: &str) -> Harness {
    let mut h = learning(name, Vec::new());
    h.app.settings.deck_count = 4;
    let ids = h.tracks(&["a", "b", "c", "d"]);
    for (deck, id) in ids.iter().enumerate() {
        h.app.load_from_library(deck, *id);
    }
    h.until("the four decks loaded", |app| {
        app.decks.iter().all(|d| d.track_id().is_some())
    });
    let parts = h.app.decks[0]
        .parts()
        .with_big_view(BigView::StemLanes)
        .with_stem_place(StemPlace::OnBigView)
        .with_position(WaveAbove::Big);
    // Each row keeps its own big view: both rows put theirs above.
    for lead in [0, 2] {
        h.app.decks[lead].set_layout(DeckSize::Full, parts);
    }
    for deck in &mut h.app.decks {
        deck.give_stems();
    }
    h.frame();
    h.frame();
    for d in 0..4 {
        assert!(h.app.decks[d].stems_on_strip(), "deck {d}: controls above");
    }
    h
}

/// Where each of deck `deck`'s stem controls was drawn, in drawing order.
fn stem_controls(h: &Harness, deck: usize) -> Vec<Rect> {
    h.app
        .learn_view
        .targets
        .iter()
        .filter(|t| matches!(t.action, Action::Stem { deck: d, .. } if d == deck))
        .map(|t| t.rect)
        .collect()
}

/// The filled rects painted in `fill`.
fn filled(shapes: &[ClippedShape], fill: eframe::egui::Color32) -> Vec<Rect> {
    fn walk(shape: &Shape, fill: eframe::egui::Color32, out: &mut Vec<Rect>) {
        match shape {
            Shape::Vec(shapes) => shapes.iter().for_each(|s| walk(s, fill, out)),
            Shape::Rect(r) if r.fill == fill => out.push(r.rect),
            _ => {}
        }
    }
    let mut out = Vec::new();
    for s in shapes {
        walk(&s.shape, fill, &mut out);
    }
    out
}

/// Deck `deck`'s block of stem controls in the strip, as drawn, checked
/// against what it holds: every control of the deck's four stems inside
/// it, from the strip's left edge to where the lanes start.
fn checked_block(h: &Harness, deck: usize) -> Rect {
    let block = h.app.decks[deck]
        .stem_block
        .unwrap_or_else(|| panic!("deck {deck}: a block of controls in its strip"));
    // Inside the strip's card line.
    let strip = h.app.decks[deck]
        .strip_rect()
        .expect("a strip")
        .shrink(crate::theme::BORDER);
    let drawn = stem_controls(h, deck);
    assert_eq!(drawn.len(), 4 * 4, "deck {deck}: four controls per stem");
    let held = drawn.iter().fold(Rect::NOTHING, |all, r| all.union(*r));
    assert!(
        block.contains_rect(held),
        "deck {deck}: the block {block:?} holds its controls {held:?}"
    );
    assert!(
        strip.contains_rect(block),
        "deck {deck}: inside its strip {strip:?}"
    );
    assert!(
        (block.left() - strip.left()).abs() < 0.5,
        "deck {deck}: from the strip's left edge: {block:?} in {strip:?}"
    );
    assert!(
        block.right() < strip.center().x,
        "deck {deck}: the controls' column only, not the lanes: {block:?}"
    );
    block
}

#[test]
fn each_deck_s_stem_controls_above_the_decks_sit_on_its_colour_dimmed() {
    let mut h = four_decks_with_lanes_above("stem-wash-colour");
    controls(&mut h).set_learning(false);
    // The mixer strips share the wash colour; only the stem blocks count here.
    h.app.settings.deck_tint = false;
    h.frame();
    let t = crate::theme::get(&h.ctx);
    let shapes = frame_with(&mut h, Vec::new());
    for d in 0..4 {
        let wash = t.deck_wash(d);
        assert_eq!(
            wash,
            t.deck(d).gamma_multiply(crate::theme::DECK_WASH),
            "deck {d}: its own colour, dimmed"
        );
        let block = h.app.decks[d].stem_block.expect("the block");
        assert_eq!(
            filled(&shapes, wash),
            vec![block],
            "deck {d}: one tint, exactly over its block"
        );
    }
    // Each deck's tint is closest to its own colour among the four.
    for d in 0..4 {
        assert_eq!(
            nearest_deck(&t, t.deck_wash(d)),
            d,
            "deck {d}'s tint reads as its colour"
        );
    }
}

/// The deck whose colour `tint` (premultiplied) is nearest to, alpha set
/// aside.
fn nearest_deck(t: &crate::theme::Theme, tint: eframe::egui::Color32) -> usize {
    let opaque = |colour: eframe::egui::Color32| {
        let [red, green, blue, alpha] = colour.to_array();
        let alpha = f32::from(alpha.max(1));
        [red, green, blue].map(|c| f32::from(c) / alpha)
    };
    let tint = opaque(tint);
    let distance = |deck: usize| -> f32 {
        let own = opaque(t.deck(deck));
        own.iter().zip(tint).map(|(p, q)| (p - q).powi(2)).sum()
    };
    (0..4)
        .min_by(|&one, &other| distance(one).total_cmp(&distance(other)))
        .expect("four decks")
}

/// The controls of the four blocks, as they were drawn before the decks'
/// tints came: relative to each strip's top left, the same for the four.
#[test]
fn the_tint_moves_no_stem_control() {
    let mut h = four_decks_with_lanes_above("stem-wash-moves");
    h.frame();
    let at = |h: &Harness, d: usize| {
        let strip = h.app.decks[d].strip_rect().expect("a strip");
        stem_controls(h, d)
            .into_iter()
            .map(|r| r.translate(-strip.min.to_vec2()))
            .collect::<Vec<_>>()
    };
    let first = at(&h, 0);
    // A stem's colour square, volume, filter knob and FX knob, stem after
    // stem, 23 px apart (the big strip's lanes and their gap).
    let one_stem = [
        (1.0, 4.0, 17.0, 20.0),
        (19.0, 3.0, 71.0, 21.0),
        (75.0, 2.0, 103.0, 22.0),
        (109.0, 2.0, 137.0, 22.0),
    ];
    let before: Vec<Rect> = (0..4)
        .flat_map(|stem| {
            one_stem.iter().map(move |&(x0, y0, x1, y1)| {
                let down = 23.0 * stem as f32;
                Rect::from_min_max((x0, y0 + down).into(), (x1, y1 + down).into())
            })
        })
        .collect();
    assert_eq!(first, before, "deck A's controls where they were");
    for d in 1..4 {
        assert_eq!(at(&h, d), first, "deck {d}'s controls as deck A's");
        checked_block(&h, d);
    }
    checked_block(&h, 0);
}

#[test]
fn learn_mode_greys_the_decks_tints() {
    let mut h = four_decks_with_lanes_above("stem-wash-grey");
    let t = crate::theme::get(&h.ctx);
    let shapes = frame_with(&mut h, Vec::new());
    for d in 0..4 {
        let block = checked_block(&h, d);
        assert!(
            filled(&shapes, t.deck_wash(d)).is_empty(),
            "deck {d}: no colour left in learn mode"
        );
        let alpha = t.deck_wash(d).a();
        let greyed = (0..=alpha).any(|light| {
            let grey = eframe::egui::Color32::from_rgba_premultiplied(light, light, light, alpha);
            filled(&shapes, grey).contains(&block)
        });
        assert!(greyed, "deck {d}: the tint in grey over its block");
    }
}
