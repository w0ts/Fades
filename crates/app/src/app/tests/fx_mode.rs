//! Switching an FX unit between Single and Group shows the new panel at
//! once: its units take their final place on the first or second frame and
//! stay there, and the decks and the mixer only move by what the FX row's
//! new height asks for.

use eframe::egui::Rect;
use fades_engine::FxMode;

use super::Harness;
use super::layout::themed;
use crate::fx_view::DrawnSide;

const NEAR: f32 = 0.5;

/// Both FX sides, and every deck card and mixer card, as last drawn.
#[derive(Debug, Clone, PartialEq)]
struct Shot {
    fx: [DrawnSide; 2],
    cards: Vec<Rect>,
}

fn shot(h: &Harness) -> Shot {
    let mut cards = Vec::new();
    for row in &h.app.drawn_rows {
        cards.extend(row.decks.iter().filter_map(|(_, card, _)| *card));
        cards.extend(row.mixer.as_ref().map(|m| m.card));
    }
    Shot {
        fx: h.app.fx.drawn,
        cards,
    }
}

fn close(a: Rect, b: Rect) -> bool {
    (a.min - b.min).length() < NEAR && (a.max - b.max).length() < NEAR
}

fn same(a: &Shot, b: &Shot) -> bool {
    a.fx.iter()
        .zip(&b.fx)
        .all(|(x, y)| close(x.card, y.card) && close(x.units, y.units))
        && a.cards.len() == b.cards.len()
        && a.cards.iter().zip(&b.cards).all(|(x, y)| close(*x, *y))
}

/// Frames until the screen stops changing; the shots after the switch.
fn frames_after(h: &mut Harness, unit: usize, mode: FxMode) -> Vec<Shot> {
    let mut out = Vec::new();
    h.app.fx.set_mode(unit, mode, &mut out);
    h.app.outbox.extend(out);
    h.app.flush();
    (0..12)
        .map(|_| {
            h.frame();
            shot(h)
        })
        .collect()
}

/// Draws until two frames in a row look the same.
fn settle(h: &mut Harness) -> Shot {
    let mut last = None;
    for _ in 0..40 {
        h.frame();
        let now = shot(h);
        if last.as_ref() == Some(&now) {
            return now;
        }
        last = Some(now);
    }
    panic!("the screen never settled: {last:?}");
}

/// The shots settle by the second frame and stay settled.
fn check_settles(shots: &[Shot], what: &str) {
    let last = shots.last().expect("frames");
    for (n, s) in shots.iter().enumerate().skip(1) {
        assert!(
            same(s, last),
            "{what}: frame {} after the switch is not final yet:\n{:?}\nfinal:\n{:?}",
            n + 1,
            s.fx,
            last.fx
        );
    }
}

/// The decks and the mixer only move down or up by the FX row's change in
/// height, keeping their size.
fn check_cards(before: &Shot, after: &Shot, what: &str) {
    let rise = |s: &Shot| s.fx.iter().map(|d| d.card.bottom()).fold(0.0, f32::max);
    let shift = rise(after) - rise(before);
    assert_eq!(before.cards.len(), after.cards.len(), "{what}: cards");
    for (b, a) in before.cards.iter().zip(&after.cards) {
        assert!(
            close(b.translate(eframe::egui::vec2(0.0, shift)), *a),
            "{what}: {b:?} became {a:?} (FX row moved by {shift})"
        );
    }
}

/// The right side's units end where they did against the card's right edge.
fn check_right_edge(s: &Shot, gap: f32, what: &str) {
    let right = s.fx[1];
    let end = right.card.right() - right.units.right();
    assert!(
        (end - gap).abs() < NEAR,
        "{what}: unit 2 ends {end} px from its card's edge, not {gap}"
    );
}

#[test]
fn switching_single_and_group_shows_the_fx_panel_at_once() {
    let mut h = themed("fx-mode");
    for unit in [0, 1] {
        let group = settle(&mut h);
        let gap = group.fx[1].card.right() - group.fx[1].units.right();
        let single = frames_after(&mut h, unit, FxMode::Single);
        let what = format!("unit {} to Single", unit + 1);
        check_settles(&single, &what);
        check_cards(&group, single.last().unwrap(), &what);
        check_right_edge(single.last().unwrap(), gap, &what);
        let back = frames_after(&mut h, unit, FxMode::Group);
        let what = format!("unit {} back to Group", unit + 1);
        check_settles(&back, &what);
        check_cards(single.last().unwrap(), back.last().unwrap(), &what);
        assert!(
            same(back.last().unwrap(), &group),
            "{what}: the screen is not as it was"
        );
    }
}
