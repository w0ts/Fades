use crate::toolkit::text;
use std::path::PathBuf;

use eframe::egui::{self, Align, Layout, RichText, Ui};
use egui_extras::TableBuilder;
use fades_library::NodeKind;

use crate::columns::{BrowserColumn, CellContext, ColumnLayout, sort_clicked};
use crate::i18n::tr;
use crate::theme;
use crate::track_edit::{Edit, TrackEdit};

use super::track_menu_view;
use super::{Browser, BrowserAction, Source, TrackDrag};
use crate::sample_view::DeckDrag;
use crate::snapshots::SnapshotDrag;
use crate::toolkit::Icon;
use crate::toolkit::button::{ICON_HALF, paint_icon};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct ColumnDrag(BrowserColumn);

#[derive(Debug, Clone, PartialEq)]
pub(super) enum Pending {
    Click(usize, bool, bool),
    /// A tap on a track of a touch screen: its card opens.
    OpenCard(i64),
    SelectAll,
    /// "Add to playlist…": opens the picker of the playlist.
    PickPlaylist,
    RemoveFrom(i64),
    Consolidate(i64),
    MoveEntries(i64, Vec<usize>, usize),
    RemoveFromHistory(i64),
    PurgeRecordings,
    /// A recording's track list, in place of the list.
    TrackList(i64),
    Rate(u8),
    /// A rating picked in the rating popup, for the tracks it named.
    RateTrack(Vec<i64>, u8),
    /// A click on a row's stars: opens the rating popup under that point.
    OpenRating(usize, egui::Pos2),
    Color(u8),
    ResetPlayed,
    /// "Share…" on the selected tracks.
    SendTracks,
    Rescan(bool),
    Edit,
    StartEdit(i64, BrowserColumn),
    /// Edits the playlist comment of a row's entry in its cell.
    StartCommentEdit(i64, usize),
    /// "Comment…" on the one selected track of a playlist.
    EditComment,
    SearchInPlaylists(i64),
    Preview(i64),
    PreviewFrom(i64, f32),
    Analyse(bool),
    SectionCues,
    BeatGrid,
    BeatGridHarder,
    Lock(bool),
    RelocateOne(i64),
    DeleteFromCollection,
    GenerateStems(i64),
    DeleteStems(i64),
}

/// How much of a track on a drive that is not connected shows.
/// The column header's height.
pub(super) const HEADER_HEIGHT: f32 = 24.0;

const AWAY_OPACITY: f32 = 0.4;

pub(super) fn drop_line(row: &egui::Response, colour: egui::Color32) {
    row.ctx.layer_painter(row.layer_id).hline(
        row.rect.x_range(),
        row.rect.top(),
        egui::Stroke::new(2.0, colour),
    );
}

/// What a dragged item shows beside the pointer: a mark, then its text.
/// A track's mark is a note in its text; a snapshot's is its file icon,
/// as its row in the left pane shows it.
fn dragged_item(ctx: &egui::Context) -> Option<(Option<Icon>, String)> {
    let track = egui::DragAndDrop::payload::<TrackDrag>(ctx)
        .map(|drag| drag.title.clone())
        .or_else(|| egui::DragAndDrop::payload::<DeckDrag>(ctx).map(|drag| drag.1.clone()));
    if let Some(title) = track {
        return Some((None, format!("♫  {title}")));
    }
    egui::DragAndDrop::payload::<SnapshotDrag>(ctx).map(|drag| (Some(Icon::File), drag.name()))
}

/// The text of the item being dragged, for the tests.
#[cfg(test)]
pub(crate) fn dragged_item_text(ctx: &egui::Context) -> Option<String> {
    dragged_item(ctx).map(|(_, text)| text)
}

pub(super) fn drag_preview(ctx: &egui::Context, list: Option<DraggedList>) {
    let (icon, text) = match dragged_item(ctx) {
        Some(item) => item,
        None => match list {
            Some(list) => {
                if list_ghost(ctx, &list) {
                    return;
                }
                (None, list.text)
            }
            None => return,
        },
    };
    let Some(pos) = ctx.pointer_latest_pos() else {
        return;
    };
    let t = theme::get(ctx);
    egui::Area::new(egui::Id::unique("track-drag"))
        .order(egui::Order::Tooltip)
        .fixed_pos(pos + egui::vec2(14.0, 10.0))
        .interactable(false)
        .show(ctx, |ui| {
            egui::Frame::new()
                .fill(t.surface)
                .stroke(egui::Stroke::new(1.0, t.accent))
                .corner_radius(0)
                .inner_margin(egui::Margin::symmetric(10, 6))
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        if let Some(icon) = icon {
                            let side = egui::Vec2::splat(2.0 * ICON_HALF);
                            let (rect, _) = ui.allocate_exact_size(side, egui::Sense::hover());
                            paint_icon(ui.painter(), rect.center(), icon, t.text);
                        }
                        ui.label(RichText::new(text).color(t.text));
                    });
                });
        });
    // A drop zone that refuses what is carried keeps its not-allowed
    // pointer.
    ctx.output_mut(|o| {
        if o.cursor_icon != egui::CursorIcon::NotAllowed {
            o.cursor_icon = egui::CursorIcon::Grabbing;
        }
    });
}

pub(super) struct DraggedList {
    pub text: String,
    pub favorite: bool,
}

/// Draws a dragged list as a copy of the widget it was taken from, the same
/// size and held at the same point. False when that widget is not known.
fn list_ghost(ctx: &egui::Context, list: &DraggedList) -> bool {
    let Some(rect) = ctx
        .dragged_id()
        .and_then(|id| ctx.read_response(id))
        .map(|r| r.rect)
    else {
        return false;
    };
    let (Some(pos), Some(origin)) = (
        ctx.pointer_latest_pos(),
        ctx.input(|i| i.pointer.press_origin()),
    ) else {
        return false;
    };
    let rect = rect.translate(pos - origin);
    let t = theme::get(ctx);
    let painter = ctx.layer_painter(egui::LayerId::new(
        egui::Order::Tooltip,
        egui::Id::unique("list-drag"),
    ));
    painter.rect(
        rect,
        2.0,
        t.surface,
        egui::Stroke::new(1.0, t.accent),
        egui::StrokeKind::Inside,
    );
    let (anchor, at, size) = if list.favorite {
        (egui::Align2::CENTER_CENTER, rect.center(), 11.0)
    } else {
        (
            egui::Align2::LEFT_CENTER,
            rect.left_center() + egui::vec2(4.0, 0.0),
            13.5,
        )
    };
    painter.with_clip_rect(rect).text(
        at,
        anchor,
        &list.text,
        egui::FontId::proportional(size),
        t.text,
    );
    ctx.set_cursor_icon(egui::CursorIcon::Grabbing);
    true
}

/// True when a button is pressed outside `rect`, a popup opened in frame
/// `opened`. A two finger tap presses and releases in the frame that opens
/// the popup, and that press must not count as a click outside it.
pub(super) fn clicked_outside(ctx: &egui::Context, rect: egui::Rect, opened: u64) -> bool {
    ctx.cumulative_frame_nr() != opened
        && ctx.input(|i| {
            i.pointer.any_pressed() && i.pointer.interact_pos().is_some_and(|p| !rect.contains(p))
        })
}

/// The column picker lays its names out in this many columns.
const PICKER_COLUMNS: usize = 4;

impl Browser {
    #[allow(clippy::too_many_lines)]
    pub(super) fn table(
        &mut self,
        ui: &mut Ui,
        deck_count: usize,
        actions: &mut Vec<BrowserAction>,
    ) {
        let played = &self.played.clone();
        let keys = self.keys;
        let previewed = self.preview.track();
        let preview_at = {
            let s = &self.preview_state;
            (s.duration_s > 0.0).then_some((s.position_s / s.duration_s) as f32)
        };
        let t = theme::get(ui.ctx());
        let header = |ui: &mut Ui, this: &mut Self, column: BrowserColumn| {
            let sorted = this.sorted(column);
            let sortable = super::matches::sorts_by(column, this.matching());
            crate::widgets::column_head(ui, this.column_title(column), sorted);
            // The whole cell reacts, not only the text.
            let cell = ui.max_rect();
            let mut zone = ui.interact(
                cell,
                egui::Id::unique(("column-header", column)),
                egui::Sense::click_and_drag(),
            );
            if sortable {
                zone = zone.on_hover_cursor(egui::CursorIcon::PointingHand);
            }
            let movable = super::matches::movable(column);
            if movable {
                zone.dnd_set_drag_payload(ColumnDrag(column));
            }
            let after = |pos: egui::Pos2| pos.x > cell.center().x;
            if let (true, Some(_), Some(pos)) = (
                movable,
                zone.dnd_hover_payload::<ColumnDrag>(),
                ui.ctx().pointer_hover_pos(),
            ) {
                let x = if after(pos) {
                    cell.right()
                } else {
                    cell.left()
                };
                ui.painter()
                    .vline(x, cell.y_range(), egui::Stroke::new(2.0, t.accent));
            }
            if let (true, Some(drag), Some(pos)) = (
                movable,
                crate::widgets::released::<ColumnDrag>(&zone),
                ui.ctx().pointer_interact_pos(),
            ) {
                this.columns.move_column(drag.0, column, after(pos));
            }
            if sortable && zone.clicked() {
                this.sort = sort_clicked(&this.sort, column);
                this.remember_sorting();
                this.recompute();
            }
            if zone.secondary_clicked()
                && let Some(pos) = zone.interact_pointer_pos()
            {
                this.columns_menu_at = Some((pos, ui.ctx().cumulative_frame_nr()));
                this.columns_menu_for = movable.then_some(column);
                this.columns_query.clear();
            }
        };
        let in_playlist = match self.source {
            Source::Node(id) => self.nodes.iter().find(|n| n.id == id),
            _ => None,
        }
        .filter(|n| n.kind == NodeKind::Playlist)
        .map(|n| n.id);
        // A playlist shared read only offers no editing: no adding,
        // removing or reordering.
        let in_playlist = in_playlist.filter(|&n| !self.shared.entries_locked(n));
        let reorderable =
            in_playlist.filter(|_| self.sort.is_empty() && self.search.trim().is_empty());
        let mut pending: Vec<Pending> = Vec::new();
        let mut of_addon = None;
        self.list_keys(ui, &mut pending);
        let mut inline = self.inline.take();
        let mut inline_shown = false;
        let mut inline_end = None;

        let ctx = ui.ctx().clone();
        // The rows' left and right edges: the score washes span them.
        let row_span = ui.available_rect_before_wrap().x_range();
        let columns = self.drawn_columns();
        self.fit_on_double_click(ui, &columns);
        let last_column = columns.last().copied();
        let mut builder = TableBuilder::new(ui);
        if std::mem::take(&mut self.scroll_to_top) {
            builder = builder.vertical_scroll_offset(0.0);
        } else if std::mem::take(&mut self.scroll_to_selected)
            && let Some(row) = self.selection.cursor()
        {
            builder = builder.scroll_to_row(row, Some(Align::Center));
        }
        let with_preview = columns.contains(&BrowserColumn::Preview);
        let with_covers = columns.contains(&BrowserColumn::Cover);
        let with_stems = columns.contains(&BrowserColumn::Stems);
        builder = builder.id_salt(self.table_salt(&columns));
        for &column in &columns {
            builder = builder.column(self.table_column(column, Some(column) == last_column));
        }
        let now = crate::played_lately::Stamp::now();
        let mut drawn_rows: Option<std::ops::Range<usize>> = None;
        builder
            .striped(true)
            .resizable(true)
            .sense(if self.touch.card.enabled {
                // A finger dragging the list scrolls it: rows only take taps.
                egui::Sense::click()
            } else {
                egui::Sense::click_and_drag()
            })
            .cell_layout(Layout::left_to_right(Align::Center))
            .header(HEADER_HEIGHT, |mut row| {
                for &column in &columns {
                    row.col(|ui| {
                        header(ui, self, column);
                        // What the User dragged a column to is kept; the
                        // last column only takes the room left.
                        if Some(column) != last_column && !ui.is_sizing_pass() {
                            self.columns.keep_width(column, ui.max_rect().width());
                        }
                    });
                }
            })
            .body(|mut body| {
                let view_rect = body.ui_mut().clip_rect();
                body.rows(self.row_height, self.view.len(), |mut row| {
                    let n = row.index();
                    let id = self.view[n];
                    drawn_rows = Some(super::column_fit::with_row(drawn_rows.take(), n));
                    let Some(track) = self.row(id) else { return };
                    let selected = self.selection.contains(n);
                    row.set_selected(selected);
                    // A selected row keeps the plain selection fill.
                    let wash = self.wash_score(id).filter(|_| !selected);
                    let marks = if with_preview {
                        self.cue_marks(id)
                    } else {
                        std::rc::Rc::from([])
                    };
                    let stems = if with_stems {
                        self.stems_path(id)
                    } else {
                        None
                    };
                    let cx = CellContext {
                        played: played.contains(&id),
                        dimmed: self.lately.dimmed(id, now),
                        keys,
                        preview_at: (previewed == Some(id)).then_some(preview_at).flatten(),
                        cues: &marks,
                        cover: if with_covers {
                            self.cover(&ctx, id)
                        } else {
                            None
                        },
                        stems: stems.as_deref(),
                        came_from: self.came_from(&track.path),
                    };
                    let mut wave = None;
                    let mut cells = Vec::with_capacity(columns.len());
                    // A track on a drive that is not connected, or not on a
                    // guest's drive, shows greyed.
                    let away = self.row_away(id, &track.path);
                    for &column in &columns {
                        row.col(|ui| {
                            if away.is_some() {
                                ui.multiply_opacity(AWAY_OPACITY);
                            }
                            if let Some(score) = wash {
                                super::score_wash::paint(
                                    ui,
                                    score,
                                    row_span,
                                    view_rect,
                                    t.score_fill,
                                );
                            }
                            cells.push((column, ui.max_rect().x_range()));
                            if let Some(edit) = inline.as_mut().filter(|e| {
                                e.id == id
                                    && e.column == column
                                    && e.entry.is_none_or(|x| x == self.view_source[n])
                            }) {
                                inline_shown = true;
                                if let Some(end) = super::inline::edit_box(ui, edit) {
                                    inline_end = Some(end);
                                }
                            } else if self.match_cell(ui, column, id)
                                || self.comment_cell(ui, column, n)
                                || self.addon_cell(ui, column, n)
                            {
                            } else if let Some(rect) = column.cell(ui, n, track, &cx, &t) {
                                wave = Some(rect);
                            }
                        });
                    }
                    let mut response = row.response();
                    if let Some(why) = &away {
                        response = response.on_hover_text(why);
                    }
                    let title = if track.artist.is_empty() {
                        track.title.clone()
                    } else {
                        format!("{} - {}", track.artist, track.title)
                    };
                    if response.drag_started() {
                        let rows: Vec<usize> = if self.selection.contains(n) {
                            self.selection.rows().collect()
                        } else {
                            vec![n]
                        };
                        response.dnd_set_drag_payload(TrackDrag {
                            id,
                            title,
                            tracks: rows.iter().map(|&r| self.view[r]).collect(),
                            entries: reorderable.map(|node| {
                                (node, rows.iter().map(|&r| self.view_source[r]).collect())
                            }),
                        });
                    }
                    if let Some(drag) = response.dnd_hover_payload::<TrackDrag>()
                        && drag
                            .entries
                            .as_ref()
                            .is_some_and(|(node, _)| Some(*node) == reorderable)
                    {
                        drop_line(&response, t.accent);
                    }
                    if let Some(drag) = crate::widgets::released::<TrackDrag>(&response)
                        && let Some((node, entries)) = &drag.entries
                        && Some(*node) == reorderable
                    {
                        pending.push(Pending::MoveEntries(
                            *node,
                            entries.clone(),
                            self.view_source[n],
                        ));
                    }
                    let on_wave = wave.zip(response.hover_pos()).and_then(|(r, p)| {
                        crate::columns::cue_under(r, p, &marks)
                            .or_else(|| crate::columns::preview_fraction(r, p))
                    });
                    // The popup opens under the stars, left-aligned with them.
                    let on_stars = response.hover_pos().and_then(|p| {
                        let (_, x) = cells
                            .iter()
                            .find(|(c, x)| *c == BrowserColumn::Rating && x.contains(p.x))?;
                        crate::star_rating::star_at(p.x - x.min, crate::star_rating::STAR_WIDTH)?;
                        Some(egui::pos2(x.min, response.rect.bottom()))
                    });
                    if on_wave.is_some() || on_stars.is_some() {
                        response.ctx.set_cursor_icon(egui::CursorIcon::PointingHand);
                    }
                    if response.clicked() {
                        if let Some(at) = on_wave {
                            pending.push(Pending::PreviewFrom(id, at));
                        }
                        let m = response.ctx.input(|i| i.modifiers);
                        let only = self.selection.len() == 1 && self.selection.contains(n);
                        let in_several = self.selection.len() > 1 && self.selection.contains(n);
                        if let Some(at) = on_stars {
                            // Stars inside a selection of several keep the
                            // selection: the popup rates all of it.
                            if !in_several {
                                pending.push(Pending::Click(n, m.shift, m.command));
                            }
                            pending.push(Pending::OpenRating(n, at));
                        } else {
                            if only
                                && !m.shift
                                && !m.command
                                && !response.double_clicked()
                                && let Some(pos) = response.interact_pointer_pos()
                                && let Some(&(column, _)) =
                                    cells.iter().find(|(_, x)| x.contains(pos.x))
                            {
                                pending.push(if column == BrowserColumn::PlaylistComment {
                                    Pending::StartCommentEdit(id, self.view_source[n])
                                } else {
                                    Pending::StartEdit(id, column)
                                });
                            }
                            pending.push(Pending::Click(n, m.shift, m.command));
                            pending.push(Pending::OpenCard(id));
                        }
                    }
                    if response.secondary_clicked() && !self.selection.contains(n) {
                        pending.push(Pending::Click(n, false, false));
                    }
                    let (path, rating, color) = (track.path.clone(), track.rating, track.color);
                    crate::widgets::panel_menu(&response, |ui| {
                        // A shared row with a local copy shows the copy's own marks.
                        let (rating, color) = self
                            .row(self.menu_track(id))
                            .map_or((rating, color), |t| (t.rating, t.color));
                        let panel = track_menu_view::Panel {
                            facts: self.menu_facts(id, &path, deck_count, in_playlist),
                            shown: id,
                            path: &path,
                            rating,
                            color,
                        };
                        let mut out = track_menu_view::Out {
                            pending: &mut pending,
                            actions: &mut *actions,
                        };
                        let Some(on) = self.addon_selection() else {
                            track_menu_view::show(ui, &panel, &mut out);
                            return;
                        };
                        if let Some(entry) = Self::addon_panel(ui, &on, &panel, &mut out) {
                            of_addon = Some((on, entry));
                        }
                    });
                });
            });
        if let Some(rows) = drawn_rows {
            self.drawn_rows = rows;
        }

        if let Some(((key, rows), entry)) = of_addon {
            crate::addon::rows_picked(&key, &rows, entry);
        }
        match (inline, inline_end) {
            (Some(edit), Some(true)) => self.commit_edit(&edit),
            (Some(edit), None) if !inline_shown => self.commit_edit(&edit),
            (edit, None) => self.inline = edit,
            (_, Some(_)) => {}
        }
        for p in pending {
            self.apply(p);
        }
    }

    pub(super) fn columns_popup(&mut self, ctx: &egui::Context) {
        let Some((at, opened)) = self.columns_menu_at else {
            return;
        };
        let area = egui::Area::new(egui::Id::unique("browser-columns-menu"))
            .order(egui::Order::Foreground)
            .fixed_pos(at)
            .constrain(true)
            .show(ctx, |ui| {
                egui::Frame::menu(ui.style()).show(ui, |ui| self.columns_menu(ui));
            });
        crate::escape::menu_shown(ctx);
        if clicked_outside(ctx, area.response.rect, opened)
            || ctx.input(|i| i.key_pressed(egui::Key::Escape))
        {
            self.columns_menu_at = None;
        }
    }

    pub(super) fn columns_menu(&mut self, ui: &mut Ui) {
        // Size of the unfiltered list, kept while searching so the menu does
        // not jump around.
        let size_id = egui::Id::unique("browser-columns-menu-size");
        let full: Option<egui::Vec2> = ui.data(|d| d.get_temp(size_id));
        self.move_buttons(ui);
        text::note(ui, tr("Columns"));
        let field = ui.add(
            egui::TextEdit::singleline(&mut self.columns_query)
                .hint_text(tr("Search"))
                .desired_width(full.map_or(160.0, |s| s.x)),
        );
        if !field.has_focus() && !field.lost_focus() {
            field.request_focus();
        }
        let query = self.columns_query.trim().to_lowercase();
        let shown: Vec<BrowserColumn> = BrowserColumn::ALL
            .iter()
            .copied()
            .filter(|&c| self.column_offered(c))
            .filter(|c| c.name().to_lowercase().contains(&query))
            .collect();
        if field.lost_focus()
            && ui.input(|i| i.key_pressed(egui::Key::Enter))
            && let Some(&first) = shown.first()
        {
            self.columns.set_shown(first, !self.columns.is_shown(first));
            field.request_focus();
        }
        let grid = ui.scope(|ui| {
            if let Some(size) = full.filter(|_| !query.is_empty()) {
                ui.set_min_size(size);
                ui.set_max_width(size.x);
            }
            if shown.is_empty() {
                text::note(ui, tr("No matches"));
                return;
            }
            let per_column = BrowserColumn::ALL.len().div_ceil(PICKER_COLUMNS);
            ui.horizontal_top(|ui| {
                for part in shown.chunks(per_column) {
                    ui.vertical(|ui| {
                        for &column in part {
                            let mut shown = self.columns.is_shown(column);
                            if crate::widgets::check(ui, &mut shown, column.name()).changed() {
                                self.columns.set_shown(column, shown);
                            }
                        }
                    });
                }
            });
        });
        if query.is_empty() {
            let size = grid.response.rect.size();
            if full != Some(size) {
                ui.data_mut(|d| d.insert_temp(size_id, size));
                ui.ctx().request_repaint();
            }
        }
        ui.separator();
        if ui.button(tr("Reset columns")).clicked() {
            self.set_columns(&ColumnLayout::default());
        }
    }

    /// "Move left" and "Move right" for the header the menu was opened on:
    /// the same move as dragging it past its neighbour. The menu stays open
    /// so the column can be stepped several places.
    fn move_buttons(&mut self, ui: &mut Ui) {
        let Some(column) = self.columns_menu_for else {
            return;
        };
        let drawn: Vec<BrowserColumn> = self
            .drawn_columns()
            .into_iter()
            .filter(|&c| super::matches::movable(c))
            .collect();
        text::note(ui, self.column_title(column));
        ui.horizontal(|ui| {
            for (label, right) in [("Move left", false), ("Move right", true)] {
                let to = crate::columns::neighbour(&drawn, column, right);
                if ui
                    .add_enabled(to.is_some(), egui::Button::new(tr(label)))
                    .clicked()
                    && let Some(to) = to
                {
                    self.columns.move_column(column, to, right);
                }
            }
        });
        ui.separator();
    }

    pub(super) fn list_keys(&self, ui: &Ui, pending: &mut Vec<Pending>) {
        // The Digitone II's editor under the pointer has the keyboard.
        if ui.ctx().text_edit_focused() || crate::dn2::editor_rules::has_keys(ui.ctx()) {
            return;
        }
        let (all, delete) = ui.input_mut(|i| {
            (
                i.consume_key(egui::Modifiers::COMMAND, egui::Key::A),
                i.consume_key(egui::Modifiers::NONE, egui::Key::Delete)
                    | i.consume_key(egui::Modifiers::NONE, egui::Key::Backspace),
            )
        });
        if all {
            pending.push(Pending::SelectAll);
        }
        if delete && self.selection.len() > 0 {
            match self.source {
                Source::Node(node)
                    if self
                        .nodes
                        .iter()
                        .any(|n| n.id == node && n.kind == NodeKind::Playlist)
                        && !self.shared.entries_locked(node) =>
                {
                    pending.push(Pending::RemoveFrom(node));
                }
                Source::History(session) => pending.push(Pending::RemoveFromHistory(session)),
                Source::Recordings => pending.push(Pending::PurgeRecordings),
                Source::Loops => {
                    if let Some(list) = self.loops {
                        pending.push(Pending::RemoveFrom(list));
                    }
                }
                _ => {}
            }
        }
    }

    pub(super) fn apply(&mut self, pending: Pending) {
        let result = match pending {
            Pending::Click(row, shift, command) => {
                self.selection.click(row, shift, command);
                return;
            }
            Pending::SelectAll => {
                self.selection.select_all(self.view.len());
                return;
            }
            Pending::StartEdit(id, column) => return self.start_edit(id, column),
            Pending::StartCommentEdit(id, entry) => return self.start_comment_edit(id, entry),
            Pending::EditComment => return self.open_comment_dialog(),
            Pending::OpenRating(row, at) => return self.open_rating(row, at),
            Pending::ResetPlayed => {
                let tracks = self.acting_selection();
                self.reset_played(&tracks);
                return;
            }
            Pending::SendTracks => return self.send_selection(),
            Pending::PickPlaylist => return self.open_playlist_picker(),
            Pending::Color(_) | Pending::Rate(_) | Pending::RateTrack(..) | Pending::Lock(_) => {
                return self.edit_selection(&pending);
            }
            Pending::RemoveFrom(node) => {
                let entries = self.selected_entries();
                self.selection.clear();
                self.with_lib(|lib| lib.remove_entries(node, &entries))
            }
            Pending::Consolidate(node) => {
                let shown = self.view_source.clone();
                self.with_lib(|lib| lib.consolidate_playlist(node, &shown))
            }
            Pending::MoveEntries(node, entries, to) => {
                self.selection.clear();
                self.with_lib(|lib| lib.move_playlist_entries(node, &entries, to))
            }
            Pending::Rescan(quick) => {
                let tracks = self.resolve_selection();
                self.ask_rescan(tracks, quick);
                return;
            }
            Pending::Analyse(special) => {
                let tracks = self.resolve_selection();
                if special {
                    self.analysis_dialog = Some((
                        tracks,
                        self.default_parts(),
                        super::analysis_scope::Scope::Outdated,
                    ));
                } else {
                    self.ask_analyse(&tracks);
                }
                return;
            }
            Pending::SectionCues => return self.section_cues_on_selection(),
            Pending::BeatGrid => return self.beat_grid_on_selection(),
            Pending::BeatGridHarder => return self.harder_on_selection(),
            Pending::OpenCard(id) => return self.open_card(id),
            Pending::Preview(id) => {
                if let Some(action) = self.preview(id, None) {
                    self.tree_actions.push(action);
                }
                return;
            }
            Pending::PreviewFrom(id, at) => {
                if let Some(action) = self.preview(id, Some(at)) {
                    self.tree_actions.push(action);
                }
                return;
            }
            Pending::SearchInPlaylists(id) => {
                match self.with_lib_value(|lib| lib.playlists_with(id)) {
                    Ok(lists) => self.found_in = Some((id, lists)),
                    Err(e) => crate::toast::error(e.to_string()),
                }
                return;
            }
            Pending::Edit => {
                let tracks = self.resolve_selection();
                if !tracks.is_empty() {
                    let mut edit = TrackEdit::new(tracks);
                    edit.set_overview(&self.rows);
                    self.load_edit(&mut edit);
                    self.editing = Some(edit);
                }
                return;
            }
            Pending::RelocateOne(id) => return self.relocate_one(id),
            Pending::GenerateStems(id) => return self.generate_stems(id),
            Pending::DeleteStems(id) => return self.delete_stems(id),
            Pending::DeleteFromCollection => return self.delete_selection(),
            Pending::PurgeRecordings => return self.purge_recordings(),
            Pending::TrackList(id) => return self.open_recording_tracks(id),
            Pending::RemoveFromHistory(session) => self.remove_selected_from_history(session),
        };
        Self::report(result);
        self.recompute();
    }

    fn remove_selected_from_history(&mut self, session: i64) -> fades_library::Result<()> {
        let positions: Vec<i64> = self
            .selected_entries()
            .into_iter()
            .filter_map(|i| self.history_positions.get(i).map(|&(_, p)| p))
            .collect();
        self.selection.clear();
        self.with_lib(|lib| lib.remove_history_entries(session, &positions))
    }

    /// Rates, colours or locks the selected tracks (or the tracks of a
    /// `RateTrack`).
    pub(super) fn edit_selection(&mut self, pending: &Pending) {
        let tracks = match pending {
            Pending::RateTrack(ids, _) => ids.clone(),
            _ => self.resolve_selection(),
        };
        let edit = match *pending {
            Pending::Rate(rating) | Pending::RateTrack(_, rating) => Edit::Rating(rating),
            Pending::Color(color) => Edit::Color(color),
            Pending::Lock(locked) => {
                let result = self.with_lib(|lib| lib.set_locked(&tracks, locked));
                for &id in &tracks {
                    self.refresh_track(id);
                }
                return Self::report(result);
            }
            _ => return,
        };
        let edits: Vec<(i64, Vec<Edit>)> =
            tracks.iter().map(|&id| (id, vec![edit.clone()])).collect();
        self.edit_tracks(&edits, None);
    }

    pub(super) fn preview(&mut self, id: i64, from: Option<f32>) -> Option<BrowserAction> {
        if let Some(why) = self.remote_away(id) {
            crate::toast::warning(why);
            return None;
        }
        if let Some(why) = self.track_unavailable(id) {
            crate::toast::warning(why);
            return None;
        }
        let track = self.row(id)?;
        let path = PathBuf::from(fades_library::drives::file_part(&track.path));
        let title = if track.artist.is_empty() {
            track.title.clone()
        } else {
            format!("{} - {}", track.artist, track.title)
        };
        Some(BrowserAction::Preview(
            self.preview.load_or_play(id, path, title, from),
        ))
    }

    /// Asks for a folder and looks in it for the track's file: one match
    /// is taken, several are offered to choose from.
    pub(super) fn relocate_one(&mut self, id: i64) {
        let Some(old) = self
            .row(id)
            .map(|r| fades_library::drives::file_of(&r.path).to_path_buf())
        else {
            return;
        };
        self.dialog.open(
            move || {
                let root = crate::native_dialog::FileDialog::new().pick_folder()?;
                let index = fades_library::maintenance::FolderIndex::scan(&root);
                Some(index.candidates(&old))
            },
            move |b: &mut Self, found: Vec<std::path::PathBuf>| b.relocate_found(id, found),
        );
    }

    pub(super) fn relocate_found(&mut self, id: i64, found: Vec<std::path::PathBuf>) {
        let free = self.with_lib_value(|lib| {
            let mut free = Vec::new();
            for path in found {
                if lib.track_by_path(&path.to_string_lossy())?.is_none() {
                    free.push(path);
                }
            }
            Ok(free)
        });
        let free = match free {
            Ok(free) => free,
            Err(e) => return crate::toast::error(e.to_string()),
        };
        match free.as_slice() {
            [] => crate::toast::info(tr("The track's file is not in that folder.")),
            [only] => self.relocate_one_to(id, only),
            _ => self.relocating = Some((id, free)),
        }
    }

    pub(super) fn relocate_one_to(&mut self, id: i64, file: &std::path::Path) {
        let path = file.to_string_lossy().into_owned();
        let result = self.with_lib(|lib| {
            if lib.track_by_path(&path)?.is_some() {
                return Err(fades_library::Error::Invalid(
                    "That file is in the collection already.".into(),
                ));
            }
            lib.set_track_path(id, &path)
        });
        Self::report(result);
        self.refresh_changed(&[id]);
    }
}
