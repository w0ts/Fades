//! With 4 FX units the FX row puts all four in one row, full size, when
//! each side holds its two at their normal width, and stacks each side's
//! two compact otherwise. Either way the right side's units end against
//! its right edge, where unit 2 ends with 2 units.

use eframe::egui::{Rect, vec2};
use fades_engine::FxMode;

use super::Harness;
use super::layout::themed;
use crate::fx_view::DrawnSide;

const NEAR: f32 = 0.5;

/// Wide enough for two full units on each side.
const WIDE: f32 = 2600.0;
/// The usual test window: too narrow for that.
const NARROW: f32 = 1500.0;

/// The FX sides and every unit, once two frames in a row look the same.
fn settle(h: &mut Harness) -> ([DrawnSide; 2], [Rect; 4]) {
    let mut last = None;
    for _ in 0..40 {
        h.frame();
        let now = (h.app.fx.drawn, h.app.fx.drawn_units);
        if last == Some(now) {
            return now;
        }
        last = Some(now);
    }
    panic!("the FX row never settled: {last:?}");
}

/// The FX row at `width` with `units` FX units.
fn row(h: &mut Harness, width: f32, units: usize) -> ([DrawnSide; 2], [Rect; 4]) {
    h.screen = vec2(width, 1400.0);
    h.app.settings.fx_units = units;
    settle(h)
}

/// How far the right side's units end from its card's right edge with 2
/// units at `width`.
fn right_margin(h: &mut Harness, width: f32) -> f32 {
    let (sides, _) = row(h, width, 2);
    sides[1].card.right() - sides[1].units.right()
}

fn check_ends_right(sides: &[DrawnSide; 2], unit: Rect, margin: f32, what: &str) {
    let end = sides[1].card.right() - unit.right();
    assert!(
        (end - margin).abs() < NEAR,
        "{what}: ends {end} px from the right card's edge, not {margin}"
    );
}

#[test]
fn four_units_share_one_row_when_it_holds_them() {
    let mut h = themed("fx-row-wide");
    let margin = right_margin(&mut h, WIDE);
    let (two, _) = row(&mut h, WIDE, 2);
    let (sides, units) = row(&mut h, WIDE, 4);
    for (n, unit) in units.iter().enumerate() {
        assert!(
            (unit.top() - units[0].top()).abs() < NEAR,
            "unit {} is not on the first row: {unit:?} vs {:?}",
            n + 1,
            units[0]
        );
    }
    // Left: 1 then 3 from the left edge; right: 2 then 4 up to the right one.
    assert!((units[0].left() - two[0].units.left()).abs() < NEAR);
    assert!(units[0].right() < units[2].left(), "1 before 3");
    assert!(units[1].right() < units[3].left(), "2 before 4");
    check_ends_right(&sides, units[3], margin, "unit 4");
    // As tall as the row with 2 units: the same full units.
    for side in 0..2 {
        let (four, two) = (sides[side].card.height(), two[side].card.height());
        assert!(
            (four - two).abs() < NEAR,
            "side {side}: {four} tall, {two} with 2 units"
        );
    }
}

#[test]
fn four_units_stack_when_one_row_cannot_hold_them_and_end_right() {
    let mut h = themed("fx-row-narrow");
    let margin = right_margin(&mut h, NARROW);
    let mut out = Vec::new();
    // Unit 4 narrower than unit 2: each still ends against the edge.
    h.app.fx.set_mode(3, FxMode::Single, &mut out);
    h.app.outbox.extend(out);
    h.app.flush();
    let (sides, units) = row(&mut h, NARROW, 4);
    assert!(units[2].top() > units[0].bottom(), "3 under 1");
    assert!(units[3].top() > units[1].bottom(), "4 under 2");
    check_ends_right(&sides, units[1], margin, "unit 2");
    check_ends_right(&sides, units[3], margin, "unit 4");
    assert!(
        (units[0].left() - units[2].left()).abs() < NEAR,
        "left side from its edge"
    );
}
