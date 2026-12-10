//! The columns of a right-click panel (the mixer's, the FX row's): side by
//! side, a line between them, a caption over each, one button with an icon
//! per choice, lit when it is on, no submenus. A switch leaves the panel
//! open; a choice closes it.

use std::borrow::Cow;

use eframe::egui::Ui;

use crate::deck_view::layout_menu::{MIN_COLUMN, ROW_GAP, TEXT, panel_button};
use crate::i18n::tr;
use crate::toolkit::{self, Icon, Space};
use crate::widgets;

/// One button of a column.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Choice {
    pub icon: Icon,
    /// Its text (passed through `tr`): a fixed label, or one made at run
    /// time (a controller input).
    pub label: Cow<'static, str>,
    /// On (a switch) or the one picked (a choice): lit.
    pub on: bool,
    /// A switch leaves the panel open; a choice closes it.
    pub keeps_open: bool,
    /// The longer text of a short label.
    pub hint: Option<&'static str>,
}

/// A column: its caption and its buttons.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Column {
    pub caption: &'static str,
    pub choices: Vec<Choice>,
}

/// The columns side by side, a line between them. Returns the column and
/// the button clicked, if one was; a choice closes the panel.
pub(crate) fn show(ui: &mut Ui, columns: &[Column]) -> Option<(usize, usize)> {
    let mut clicked = None;
    // `ui.separator()` in a side-by-side layout runs the whole available
    // height, which in a popup is the window's: the lines are drawn after
    // the columns, over their own height.
    let mut lines = Vec::new();
    let laid = ui.horizontal_top(|ui| {
        for (n, column) in columns.iter().enumerate() {
            if n > 0 {
                ui.add_space(Space::L);
                lines.push(ui.cursor().left());
                ui.add_space(Space::L);
            }
            if let Some(i) = ui.vertical(|ui| draw_column(ui, column)).inner {
                clicked = Some((n, i));
            }
        }
    });
    let stroke = ui.visuals().widgets.noninteractive.bg_stroke;
    for x in lines {
        ui.painter().vline(x, laid.response.rect.y_range(), stroke);
    }
    clicked
}

fn draw_column(ui: &mut Ui, column: &Column) -> Option<usize> {
    ui.spacing_mut().item_spacing.y = ROW_GAP;
    let width = column_width(ui, column);
    ui.set_width(width);
    crate::toolkit::text::caption(ui, tr(column.caption));
    let mut clicked = None;
    for (i, choice) in column.choices.iter().enumerate() {
        let response = ui.add(panel_button(
            choice.icon,
            tr(&choice.label),
            choice.on,
            width,
        ));
        let response = match choice.hint {
            Some(hint) => response.on_hover_text(tr(hint)),
            None => response,
        };
        if response.clicked() {
            clicked = Some(i);
            if !choice.keeps_open {
                ui.close();
            }
        }
    }
    clicked
}

/// The width of `column`: its widest button or caption.
fn column_width(ui: &Ui, column: &Column) -> f32 {
    let caption = widgets::hud_job(
        tr(column.caption),
        10.0,
        widgets::LABEL_TRACKING,
        ui.visuals().text_color(),
    );
    let caption = ui.painter().layout_job(caption).size().x;
    column
        .choices
        .iter()
        .map(|c| toolkit::button::icon_text_width(ui, tr(&c.label), TEXT))
        .fold(caption.max(MIN_COLUMN), f32::max)
}

#[cfg(test)]
mod tests {
    use super::*;
    use eframe::egui::{self, RawInput, Rect, pos2, vec2};

    fn column(caption: &'static str, labels: &[&'static str]) -> Column {
        Column {
            caption,
            choices: labels
                .iter()
                .map(|&label| Choice {
                    icon: Icon::Wand,
                    label: label.into(),
                    on: false,
                    keeps_open: true,
                    hint: None,
                })
                .collect(),
        }
    }

    /// The height the columns take when the window under them is `window`
    /// tall: the line between columns must not stretch to it.
    fn height_in(window: f32, columns: &[Column]) -> f32 {
        let ctx = egui::Context::default();
        let input = RawInput {
            screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), vec2(800.0, window))),
            ..RawInput::default()
        };
        let mut height = 0.0;
        let mut out = ctx.run_ui(input, |ui| {
            egui::CentralPanel::default().show(ui, |ui| {
                height = ui.scope(|ui| show(ui, columns)).response.rect.height();
            });
        });
        out.textures_delta.clear();
        height
    }

    #[test]
    fn two_columns_do_not_stretch_to_the_height_of_the_window() {
        let columns = [
            column("Show", &["Crossfader", "FX row"]),
            column("FX units", &["2 FX units", "4 FX units"]),
        ];
        let short = height_in(300.0, &columns);
        let tall = height_in(1200.0, &columns);
        assert!(short < 300.0 - 20.0, "short window: {short}");
        assert!(
            (tall - short).abs() < 1.0,
            "the panel grew with the window: {short} then {tall}"
        );
    }
}
