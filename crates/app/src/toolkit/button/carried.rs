//! A button carried by a drag (a hot cue pad moved to another): a copy of
//! it follows the pointer, and the button it would land on is outlined.

use eframe::egui::{
    Align2, Color32, Context, CornerRadius, CursorIcon, Id, LayerId, Order, Rect, Stroke,
    StrokeKind, Ui,
};

use super::{RADIUS, paint_text};
use crate::toolkit::{ink_on, palette, sans};

/// The outline of the copy under the pointer.
const GHOST_STROKE: f32 = 1.0;
/// The outline of the button a drop would land on.
const LANDING_STROKE: f32 = 2.0;

/// A lit copy of the button at `rect` (its `fill`, its `text` in
/// `text_size`, slanted when `italic`), held at the point the pointer took
/// it, over everything else. Only painted: it takes no pointer, so the
/// button under it still sees the drop.
pub fn ghost(
    ctx: &Context,
    rect: Rect,
    (text, text_size, fill, italic): (&str, f32, Color32, bool),
) {
    let (Some(pos), Some(origin)) = (
        ctx.pointer_latest_pos(),
        ctx.input(|i| i.pointer.press_origin()),
    ) else {
        return;
    };
    let rect = rect.translate(pos - origin);
    let painter = ctx.layer_painter(LayerId::new(Order::Tooltip, Id::unique("carried button")));
    painter.rect(
        rect,
        CornerRadius::same(RADIUS),
        fill,
        Stroke::new(GHOST_STROKE, palette().text),
        StrokeKind::Inside,
    );
    let label = (text, sans(text_size), ink_on(fill), italic);
    paint_text(&painter, rect.center(), Align2::CENTER_CENTER, label);
    ctx.set_cursor_icon(CursorIcon::Grabbing);
}

/// Outlines the button at `rect`: what is carried would land there.
pub fn landing(ui: &Ui, rect: Rect) {
    ui.painter().rect_stroke(
        rect,
        CornerRadius::same(RADIUS),
        Stroke::new(LANDING_STROKE, palette().text),
        StrokeKind::Inside,
    );
}
