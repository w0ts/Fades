//! The columns of a right-click panel (the mixer's, the FX row's): side by
//! side, a line between them, a caption over each, one button with an icon
//! per choice, lit when it is on, no submenus. A switch leaves the panel
//! open; a choice closes it.

use eframe::egui::Ui;

use crate::deck_view::layout_menu::{MIN_COLUMN, ROW_GAP, TEXT, panel_button};
use crate::i18n::tr;
use crate::toolkit::{self, Icon};
use crate::widgets;

/// One button of a column.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Choice {
    pub icon: Icon,
    pub label: &'static str,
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
    ui.horizontal_top(|ui| {
        for (n, column) in columns.iter().enumerate() {
            if n > 0 {
                ui.separator();
            }
            if let Some(i) = ui.vertical(|ui| draw_column(ui, column)).inner {
                clicked = Some((n, i));
            }
        }
    });
    clicked
}

fn draw_column(ui: &mut Ui, column: &Column) -> Option<usize> {
    ui.spacing_mut().item_spacing.y = ROW_GAP;
    let width = column_width(ui, column);
    ui.set_width(width);
    widgets::caption(ui, tr(column.caption));
    let mut clicked = None;
    for (i, choice) in column.choices.iter().enumerate() {
        let response = ui.add(panel_button(
            choice.icon,
            tr(choice.label),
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
        .map(|c| toolkit::button::icon_text_width(ui, tr(c.label), TEXT))
        .fold(caption.max(MIN_COLUMN), f32::max)
}
