//! Panels (decks, mixer, effects) and the small labels inside them.

use eframe::egui::{CornerRadius, Frame, InnerResponse, Margin, Response, RichText, Ui};

use super::{palette, sans};

/// A panel: a slightly raised block on the dark window. The gap around it
/// is the separator, so panels need no outlines.
pub fn panel<R>(ui: &mut Ui, add: impl FnOnce(&mut Ui) -> R) -> InnerResponse<R> {
    Frame::new()
        .fill(palette().panel)
        .corner_radius(CornerRadius::same(3))
        .inner_margin(Margin::same(8))
        .show(ui, add)
}

/// A small label above or beside a group of controls.
pub fn label(ui: &mut Ui, text: &str) -> Response {
    ui.label(
        RichText::new(text.to_uppercase())
            .font(sans(9.5))
            .color(palette().text_faint),
    )
}
