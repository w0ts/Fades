//! Where something carried would land: a zone that takes it is outlined
//! and says what a drop does; one that refuses it shows the forbidden
//! sign, why, and the not-allowed pointer (a drop there does nothing).

use eframe::egui::{Align2, Color32, CursorIcon, Pos2, Rect, Stroke, StrokeKind, Ui, vec2};

use super::{Space, Type, palette, sans};

/// The outline of the zone.
const OUTLINE: f32 = 2.0;
/// How much of the outline's colour washes the zone.
const WASH: f32 = 0.12;
/// The forbidden sign's radius and stroke.
const SIGN_RADIUS: f32 = 14.0;
const SIGN_STROKE: f32 = 3.0;

/// The zone `rect` takes what is carried: outlined, with `text` (what a
/// drop does) in its middle.
pub fn takes(ui: &Ui, rect: Rect, text: &str) {
    let colour = palette().lit;
    wash(ui, rect, colour);
    ui.painter().text(
        rect.center(),
        Align2::CENTER_CENTER,
        text,
        sans(Type::BODY),
        palette().text,
    );
}

/// The zone `rect` refuses what is carried: the forbidden sign, `why`
/// under it, and the not-allowed pointer.
pub fn refuses(ui: &Ui, rect: Rect, why: &str) {
    let colour = palette().danger;
    wash(ui, rect, colour);
    let centre = rect.center() - vec2(0.0, SIGN_RADIUS);
    forbidden_sign(ui, centre, colour);
    ui.painter().text(
        centre + vec2(0.0, SIGN_RADIUS + Space::L),
        Align2::CENTER_TOP,
        why,
        sans(Type::BODY),
        palette().text,
    );
    ui.ctx().set_cursor_icon(CursorIcon::NotAllowed);
}

fn wash(ui: &Ui, rect: Rect, colour: Color32) {
    let painter = ui.painter();
    painter.rect_filled(rect, 0.0, colour.gamma_multiply(WASH));
    painter.rect_stroke(rect, 0.0, Stroke::new(OUTLINE, colour), StrokeKind::Inside);
}

/// A circle crossed from its top left to its bottom right.
fn forbidden_sign(ui: &Ui, centre: Pos2, colour: Color32) {
    let stroke = Stroke::new(SIGN_STROKE, colour);
    let painter = ui.painter();
    painter.circle_stroke(centre, SIGN_RADIUS, stroke);
    let corner = vec2(1.0, 1.0) * (SIGN_RADIUS * std::f32::consts::FRAC_1_SQRT_2);
    painter.line_segment([centre - corner, centre + corner], stroke);
}
