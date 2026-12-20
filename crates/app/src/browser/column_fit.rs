//! The widths of the track list's columns: kept in the column layout (so
//! every list and the next start show them), and fitted to their text by a
//! double click on a column's right separator in the header.

use std::ops::Range;

use eframe::egui::{self, RichText, Ui};
use egui_extras::Column;

use super::Browser;
use crate::columns::{BrowserColumn, CellContext};
use crate::played_lately::Stamp;
use crate::widgets::Sorted;

/// The salt of the list's table: the columns drawn and the count of width
/// changes made outside the table, so such a change lays the columns out
/// again from the kept widths.
pub(super) type TableSalt<'a> = (&'static str, &'a [BrowserColumn], u32);

/// The narrowest the last column gets.
const LAST_MIN_WIDTH: f32 = 80.0;

/// The rows drawn so far this frame (`rows`), with row `n`.
pub(super) fn with_row(rows: Option<Range<usize>>, n: usize) -> Range<usize> {
    rows.map_or(n..n + 1, |r| r.start.min(n)..r.end.max(n + 1))
}

impl Browser {
    /// Takes a column layout from outside the list (the settings, a reset):
    /// the table lays its columns out again from its widths.
    pub(crate) fn set_columns(&mut self, layout: &crate::columns::ColumnLayout) {
        self.columns.clone_from(layout);
        self.widths_epoch = self.widths_epoch.wrapping_add(1);
    }

    /// Where `column` stands in the sorting the list is drawn in.
    pub(super) fn sorted(&self, column: BrowserColumn) -> Sorted {
        let sorting = self.sorting();
        match sorting.iter().position(|&(c, _)| c == column) {
            Some(0) => Sorted::First(sorting[0].1),
            Some(_) => Sorted::Then(sorting[1].1),
            None => Sorted::No,
        }
    }

    /// The salt of the list's table for `columns`.
    pub(super) fn table_salt<'a>(&self, columns: &'a [BrowserColumn]) -> TableSalt<'a> {
        ("tracks", columns, self.widths_epoch)
    }

    /// How the table lays `column` out: the last one takes the room left,
    /// a free one the width the User left it at.
    pub(super) fn table_column(&self, column: BrowserColumn, last: bool) -> Column {
        if last {
            Column::remainder().at_least(LAST_MIN_WIDTH).clip(true)
        } else {
            column.width(self.columns.kept_width(column))
        }
    }

    /// Fits the column whose right separator the last frame's double click
    /// hit, if any.
    pub(super) fn fit_on_double_click(&mut self, ui: &Ui, columns: &[BrowserColumn]) {
        if let Some(column) = Self::fit_asked(ui, self.table_salt(columns), columns) {
            self.fit_column(ui, column, self.drawn_rows.clone());
        }
    }

    /// The column whose right separator the last frame's double click hit,
    /// if it can be fitted: not the last column, which takes the room left.
    pub(super) fn fit_asked(
        ui: &Ui,
        salt: TableSalt<'_>,
        columns: &[BrowserColumn],
    ) -> Option<BrowserColumn> {
        // The table keeps its state, and its separators, under this id.
        let table = ui.scope_id().with(egui::IdSalt::new(salt));
        let last = columns.len().checked_sub(1)?;
        (0..last)
            .find(|&i| {
                ui.ctx()
                    .read_response(table.with("resize_column").with(i))
                    .is_some_and(|r| r.double_clicked())
            })
            .map(|i| columns[i])
            .filter(|c| c.fits_text())
    }

    /// Fits `column` to the widest of its header and its texts in the rows
    /// drawn last (`rows`), and lays the table out again.
    pub(super) fn fit_column(&mut self, ui: &Ui, column: BrowserColumn, rows: Range<usize>) {
        let t = crate::theme::get(ui.ctx());
        let width = |text: RichText| {
            egui::WidgetText::from(text)
                .into_galley(
                    ui,
                    Some(egui::TextWrapMode::Extend),
                    f32::INFINITY,
                    egui::TextStyle::Body,
                )
                .size()
                .x
        };
        let header = width(crate::widgets::column_head_text(
            &t,
            self.column_title(column),
            self.sorted(column),
        ));
        let now = Stamp::now();
        let widest = rows
            .filter_map(|n| self.cell_text(column, n, now, &t))
            .map(width)
            .fold(header, f32::max);
        let Some(fitted) = column.width_rule().fit(widest) else {
            return;
        };
        self.columns.keep_width(column, fitted);
        self.widths_epoch = self.widths_epoch.wrapping_add(1);
    }

    /// The text row `n` shows in `column`, as drawn.
    fn cell_text(
        &self,
        column: BrowserColumn,
        n: usize,
        now: Stamp,
        t: &crate::theme::Theme,
    ) -> Option<RichText> {
        let id = *self.view.get(n)?;
        if column == BrowserColumn::PlaylistComment {
            let entry = *self.view_source.get(n)?;
            return Some(RichText::new(self.comment_at(entry)));
        }
        if let Some(mark) = self.addon_mark(column, n) {
            return Some(RichText::new(&mark.text));
        }
        let track = self.row(id)?;
        let stems = (column == BrowserColumn::Stems)
            .then(|| self.stems_path(id))
            .flatten();
        let cx = CellContext {
            played: self.played.contains(&id),
            dimmed: self.lately.dimmed(id, now),
            keys: self.keys,
            preview_at: None,
            cues: &[],
            cover: None,
            stems: stems.as_deref(),
            came_from: self.came_from(&track.path),
        };
        column.rich(n, track, &cx, t)
    }
}

#[cfg(test)]
mod tests {
    use super::with_row;

    #[test]
    fn the_rows_drawn_span_the_first_to_the_last() {
        let rows = [7, 5, 6]
            .into_iter()
            .fold(None, |r, n| Some(with_row(r, n)));
        assert_eq!(rows, Some(5..8));
    }
}
