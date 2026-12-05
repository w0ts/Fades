//! The pieces of a page shown in the library's right pane, top to bottom:
//! a header (title, status, the run switch and the settings button), the
//! tabs when it has some with a progress line under them, a toolbar, the
//! content, and a footer line for messages. An empty table or list shows
//! [`empty`] in its place.

use eframe::egui::{
    self, Align, CornerRadius, Layout, Rect, Response, RichText, Sense, Stroke, Ui, vec2,
};

use super::{Button, Icon};
use crate::i18n::tr;
use crate::theme;
use crate::widgets;

/// The header's height.
pub const HEADER: f32 = 40.0;
/// A toolbar's height.
pub const TOOLBAR: f32 = 34.0;
/// The footer line's height.
pub const FOOTER: f32 = 24.0;
/// The progress line's height.
pub const PROGRESS: f32 = 2.0;
const TITLE: f32 = 18.0;

/// The page's header: `title` (translated here), its status as a caption
/// (already translated; nothing when empty), and `right` drawn from the
/// right edge leftwards (the run switch, then the settings button).
pub fn header(ui: &mut Ui, title: &str, status: &str, right: impl FnOnce(&mut Ui)) {
    let t = theme::get(ui.ctx());
    let size = vec2(ui.available_width(), HEADER);
    ui.allocate_ui_with_layout(size, Layout::left_to_right(Align::Center), |ui| {
        ui.set_min_size(size);
        ui.label(RichText::new(tr(title)).size(TITLE).color(t.text));
        if !status.is_empty() {
            ui.add_space(4.0);
            widgets::caption(ui, status);
        }
        ui.with_layout(Layout::right_to_left(Align::Center), right);
    });
}

/// The run switch of a page's header: lit blue while the work runs.
pub fn run_switch(ui: &mut Ui, label: &str, running: bool) -> Response {
    ui.add(Button::new(label).lit(running).size(vec2(
        super::button::width(ui, label, 11.5).max(super::popup::BUTTON_MIN),
        22.0,
    )))
}

/// The header's button that opens the page's settings in Preferences.
pub fn settings_button(ui: &mut Ui, hint: &str) -> Response {
    ui.add(Button::icon(Icon::Sliders).size(vec2(30.0, 22.0)))
        .on_hover_text(tr(hint))
}

/// A toolbar: `left` from the left edge, `right` from the right edge
/// leftwards.
pub fn toolbar(ui: &mut Ui, left: impl FnOnce(&mut Ui), right: impl FnOnce(&mut Ui)) {
    let size = vec2(ui.available_width(), TOOLBAR);
    ui.allocate_ui_with_layout(size, Layout::left_to_right(Align::Center), |ui| {
        ui.set_min_size(size);
        left(ui);
        ui.with_layout(Layout::right_to_left(Align::Center), right);
    });
}

/// A thin line across the page: how far the work is (`None` while it runs
/// with no measure: a full line, half as bright).
pub fn progress(ui: &mut Ui, done: Option<f32>) {
    let t = theme::get(ui.ctx());
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), PROGRESS), Sense::hover());
    let painter = ui.painter();
    painter.rect_filled(rect, CornerRadius::ZERO, t.well);
    let (part, colour) = match done {
        Some(part) => (part.clamp(0.0, 1.0), t.accent),
        None => (1.0, t.accent.gamma_multiply(0.5)),
    };
    let filled = Rect::from_min_size(rect.min, vec2(rect.width() * part, rect.height()));
    painter.rect_filled(filled, CornerRadius::ZERO, colour);
}

/// The progress line under a page's tabs or toolbar: how far the run is
/// (`done` of `total`), or, while nothing runs, the line's room left empty
/// so the content stays where it is.
pub fn progress_line(ui: &mut Ui, run: Option<(usize, usize)>) {
    match run {
        Some((done, total)) => progress(ui, Some(part(done, total))),
        None => ui.add_space(PROGRESS),
    }
}

/// The page's middle: all the room down to the [`footer`], so the footer
/// stays at the bottom however little the content holds.
pub fn content<R>(ui: &mut Ui, add: impl FnOnce(&mut Ui) -> R) -> R {
    let room = (ui.available_height() - FOOTER - ui.spacing().item_spacing.y).max(0.0);
    let size = vec2(ui.available_width(), room);
    ui.allocate_ui_with_layout(size, Layout::top_down(Align::Min), |ui| {
        ui.set_min_size(size);
        add(ui)
    })
    .inner
}

/// How far `done` of `total` is, for [`progress`].
pub fn part(done: usize, total: usize) -> f32 {
    if total == 0 {
        0.0
    } else {
        (done as f64 / total as f64) as f32
    }
}

/// What an empty table or list shows in its middle: the page's icon,
/// one line saying what is missing (translated here) and at most one
/// button that fixes it. `true` when the button was clicked.
pub fn empty(ui: &mut Ui, icon: Icon, text: &str, action: Option<&str>) -> bool {
    let t = theme::get(ui.ctx());
    let size = ui.available_size();
    let mut clicked = false;
    ui.allocate_ui_with_layout(size, Layout::top_down(Align::Center), |ui| {
        ui.set_min_size(size);
        let lines = 16.0 + 24.0 + if action.is_some() { 32.0 } else { 0.0 };
        ui.add_space(((size.y - lines) / 2.0).max(8.0));
        let (rect, _) = ui.allocate_exact_size(vec2(24.0, 18.0), Sense::hover());
        super::button::paint_icon(ui.painter(), rect.center(), icon, t.text_faint);
        ui.label(RichText::new(tr(text)).color(t.text_dim));
        if let Some(action) = action {
            ui.add_space(4.0);
            clicked = ui
                .add(Button::new(action).role(super::Role::Primary))
                .clicked();
        }
    });
    clicked
}

/// The footer line at the bottom of a page: a seam, then `message`
/// (already translated; in red when `error`), and `right` from the right
/// edge (Undo).
pub fn footer(ui: &mut Ui, message: &str, error: bool, right: impl FnOnce(&mut Ui)) {
    let t = theme::get(ui.ctx());
    let size = vec2(ui.available_width(), FOOTER);
    let top = ui.cursor().top();
    ui.painter()
        .hline(ui.max_rect().x_range(), top, Stroke::new(1.0, t.border));
    ui.allocate_ui_with_layout(size, Layout::left_to_right(Align::Center), |ui| {
        ui.set_min_size(size);
        let colour = if error { t.danger } else { t.text_dim };
        ui.add(egui::Label::new(RichText::new(message).small().color(colour)).truncate());
        ui.with_layout(Layout::right_to_left(Align::Center), right);
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_part_done_is_safe_with_nothing_to_do() {
        assert!((part(0, 0)).abs() < f32::EPSILON);
        assert!((part(1, 4) - 0.25).abs() < f32::EPSILON);
        assert!((part(4, 4) - 1.0).abs() < f32::EPSILON);
    }

    #[test]
    fn the_progress_line_keeps_its_room_while_nothing_runs() {
        let ctx = egui::Context::default();
        let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
            let top = ui.cursor().top();
            progress_line(ui, None);
            let idle = ui.cursor().top() - top;
            let top = ui.cursor().top();
            progress_line(ui, Some((1, 4)));
            let running = ui.cursor().top() - top;
            assert!((idle - PROGRESS).abs() < f32::EPSILON, "{idle}");
            assert!(running >= PROGRESS, "{running}");
        });
        output.textures_delta.clear();
    }

    #[test]
    fn an_empty_state_reports_its_button() {
        let ctx = egui::Context::default();
        let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
            assert!(!empty(ui, Icon::Tag, "Nothing yet", Some("Look Up")));
            header(ui, "Tagging", "IDLE", |ui| {
                run_switch(ui, "Look Up", false);
            });
            footer(ui, "Done", false, |_| {});
        });
        output.textures_delta.clear();
    }
}
