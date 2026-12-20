//! Notes on playlists and comments on their entries: the window that edits a
//! note (it saves as it is typed), the "Playlist comment" column, the
//! "Comment…" panel entry, the search and the printed list.
//!
//! A comment belongs to the playlist entry (the row's index in the playlist,
//! `view_source`), never to the track: the same track in two playlists, or
//! twice in one, has a comment for each.

use crate::toolkit::text;
use std::collections::HashMap;
use std::time::Duration;

use eframe::egui::{self, RichText, Ui};
use fades_library::playlist_notes::{clean_comment, clean_note, note_preview};
use fades_library::smart::{Attribute, Context, Op, Query, Term};
use fades_library::{NodeKind, TrackRow};

use super::{Browser, Source};
use crate::columns::BrowserColumn;
use crate::i18n::tr;
use crate::toolkit::popup::{self, Answer, Popup, Size};

/// Shown after the name of a playlist that has a note.
pub(super) const NOTE_MARK: &str = " ¶";
/// How many lines of the note the tooltip shows.
const PREVIEW_LINES: usize = 6;
/// Seconds without typing before the note is saved.
const SAVE_DELAY: f64 = 0.8;

/// The note being edited, and when it is to be saved.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct NoteEditor {
    pub node: i64,
    pub title: String,
    pub text: String,
    /// What the library holds now (cleaned).
    stored: String,
    /// When the text last changed, while it is not saved.
    changed_at: Option<f64>,
}

impl NoteEditor {
    pub(super) fn new(node: i64, title: String, stored: String) -> Self {
        Self {
            node,
            title,
            text: stored.clone(),
            stored,
            changed_at: None,
        }
    }

    /// The text changed at `now` (seconds).
    pub(super) fn typed(&mut self, now: f64) {
        self.changed_at = Some(now);
    }

    /// Whether the text differs from what is saved.
    pub(super) fn pending(&self) -> bool {
        clean_note(&self.text) != self.stored
    }

    /// Whether the pause after typing is over and there is something to save.
    pub(super) fn due(&self, now: f64) -> bool {
        self.pending() && self.changed_at.is_some_and(|at| now - at >= SAVE_DELAY)
    }

    /// The text was written to the library.
    pub(super) fn saved(&mut self) {
        self.stored = clean_note(&self.text);
        self.changed_at = None;
    }

    /// What the window says about the state of the note.
    pub(super) fn status(&self) -> &'static str {
        if self.pending() { "Saving…" } else { "Saved" }
    }
}

/// The comment being written in the panel's "Comment…" window.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct CommentDialog {
    pub entry: usize,
    pub title: String,
    pub text: String,
}

/// What the browser keeps for notes and comments.
#[derive(Debug, Default)]
pub(super) struct NotesState {
    /// Every playlist's note, by node.
    pub notes: HashMap<i64, String>,
    /// The comments of the playlist shown, by entry (empty when the list is
    /// not a regular playlist).
    pub comments: Vec<String>,
    pub editor: Option<NoteEditor>,
    pub comment_dialog: Option<CommentDialog>,
}

/// Whether the "Playlist comment" column exists in a list: only in a
/// regular playlist, not in the matches shown over it.
pub(super) fn column_available(regular_playlist: bool, matching: bool) -> bool {
    regular_playlist && !matching
}

/// The columns a printed list has: the shown ones, with the comment column
/// where it belongs (and added at the end when the playlist has comments
/// but the column is hidden).
pub(super) fn print_columns(
    shown: Vec<BrowserColumn>,
    available: bool,
    has_comments: bool,
) -> Vec<BrowserColumn> {
    let mut columns: Vec<BrowserColumn> = shown
        .into_iter()
        .filter(|&c| available || c != BrowserColumn::PlaylistComment)
        .collect();
    if available && has_comments && !columns.contains(&BrowserColumn::PlaylistComment) {
        columns.push(BrowserColumn::PlaylistComment);
    }
    columns
}

/// The text a comment edit writes, `None` when it changes nothing.
pub(super) fn comment_commit(typed: &str, current: &str) -> Option<String> {
    let clean = clean_comment(typed);
    (clean != current).then_some(clean)
}

/// Whether a row passes the search: its track does, or its playlist comment
/// holds the plain words of a term (the other terms still have to match the
/// track).
pub(super) fn search_hit(query: &Query, track: &TrackRow, cx: &Context, comment: &str) -> bool {
    if query.matches_in(track, cx) {
        return true;
    }
    if comment.is_empty() {
        return false;
    }
    let Some((terms, all)) = query.as_terms() else {
        return false;
    };
    let comment = comment.to_lowercase();
    let hit = |term: &Term| {
        let in_comment = term.attribute == Attribute::All
            && term.op == Op::Contains
            && comment.contains(&term.value.to_lowercase());
        in_comment || Query::from_terms(vec![term.clone()], true).matches_in(track, cx)
    };
    if all {
        terms.iter().all(hit)
    } else {
        terms.iter().any(hit)
    }
}

impl Browser {
    /// The playlist whose entries the list shows, with their comments: a
    /// regular playlist (not a smartlist, a folder or a history), not the
    /// matches shown over it.
    pub(super) fn comment_playlist(&self) -> Option<i64> {
        let Source::Node(id) = self.source else {
            return None;
        };
        let regular = self
            .nodes
            .iter()
            .any(|n| n.id == id && n.kind == NodeKind::Playlist);
        column_available(regular, self.matching()).then_some(id)
    }

    /// Whether the list shown has the "Playlist comment" column.
    pub(crate) fn comment_column_available(&self) -> bool {
        self.comment_playlist().is_some()
    }

    /// Whether the comments of the list shown can be changed: not those of
    /// a playlist shared read only.
    fn comment_editable(&self) -> bool {
        self.comment_playlist()
            .is_some_and(|id| !self.shared.entries_locked(id))
    }

    /// Whether the columns menu offers `column`.
    pub(super) fn column_offered(&self, column: BrowserColumn) -> bool {
        // An add-on's columns come with its list, never by the picker.
        let always = column == BrowserColumn::Sync
            || BrowserColumn::OWN.contains(&column)
            || self.addon_columns().contains(&column);
        !always && (column != BrowserColumn::PlaylistComment || self.comment_column_available())
    }

    /// Loads every note (the tree's marks and tooltips).
    pub(super) fn load_notes(&mut self) {
        let notes = self
            .lib
            .as_ref()
            .ok()
            .and_then(|lib| lib.playlist_notes().ok());
        self.playlist_notes.notes = notes.unwrap_or_default();
    }

    /// Loads the comments of the playlist shown.
    pub(super) fn load_entry_comments(&mut self) {
        let comments = self.comment_playlist().and_then(|node| {
            let lib = self.lib.as_ref().ok()?;
            lib.entry_comments(node).ok()
        });
        self.playlist_notes.comments = comments.unwrap_or_default();
    }

    /// The comment of entry `entry` of the playlist shown, for the search.
    pub(super) fn comment_at(&self, entry: usize) -> &str {
        self.playlist_notes
            .comments
            .get(entry)
            .map_or("", String::as_str)
    }

    /// The first lines of a playlist's note, if it has one.
    pub(super) fn note_preview(&self, node: i64) -> Option<String> {
        let note = self.playlist_notes.notes.get(&node)?;
        let preview = note_preview(note, PREVIEW_LINES);
        (!preview.is_empty()).then_some(preview)
    }

    /// The note and the comment of each row in the order shown, for a
    /// printed list (nothing for a list that is not a regular playlist).
    pub(super) fn printed_notes(&self) -> (String, Vec<String>) {
        let Some(node) = self.comment_playlist() else {
            return (String::new(), Vec::new());
        };
        let note = self.playlist_notes.notes.get(&node).cloned();
        let comments = self
            .view_source
            .iter()
            .map(|&entry| self.comment_at(entry).to_owned())
            .collect();
        (note.unwrap_or_default(), comments)
    }

    /// The comment cell of row `n`, when `column` is the comment column.
    pub(super) fn comment_cell(&self, ui: &mut Ui, column: BrowserColumn, n: usize) -> bool {
        if column != BrowserColumn::PlaylistComment {
            return false;
        }
        let Some(&entry) = self.view_source.get(n) else {
            return true;
        };
        let text = self.comment_at(entry);
        if !text.is_empty() {
            let t = crate::theme::get(ui.ctx());
            ui.label(RichText::new(text).color(t.text))
                .on_hover_text(text);
        }
        true
    }

    /// Writes the comment of an entry of the playlist shown.
    pub(super) fn write_entry_comment(&mut self, entry: usize, text: &str) {
        let Some(node) = self.comment_playlist() else {
            return;
        };
        let result = self.with_lib(|lib| lib.set_entry_comment(node, entry, text));
        Self::report(result);
        self.recompute();
    }

    /// Edits the comment of a row's entry in its cell.
    pub(super) fn start_comment_edit(&mut self, id: i64, entry: usize) {
        if !self.inplace_edit
            || !self.comment_editable()
            || self
                .inline
                .as_ref()
                .is_some_and(|e| e.id == id && e.entry == Some(entry))
        {
            return;
        }
        let text = self.comment_at(entry).to_owned();
        self.inline = Some(super::inline::InlineEdit {
            id,
            column: BrowserColumn::PlaylistComment,
            entry: Some(entry),
            text,
            focused: false,
        });
    }

    /// Opens the note of a playlist in its window.
    pub(crate) fn open_notes(&mut self, node: i64) {
        if self
            .nodes
            .iter()
            .any(|n| n.id == node && self.shared.words_locked(n))
        {
            self.say_locked(node);
            return;
        }
        let Some(found) = self
            .nodes
            .iter()
            .find(|n| n.id == node && n.kind == NodeKind::Playlist)
        else {
            return;
        };
        let stored = self
            .playlist_notes
            .notes
            .get(&node)
            .cloned()
            .unwrap_or_default();
        self.playlist_notes.editor = Some(NoteEditor::new(node, found.name.clone(), stored));
    }

    fn save_note(&mut self, editor: &mut NoteEditor) {
        let result = self.with_lib(|lib| lib.set_playlist_note(editor.node, &editor.text));
        if result.is_ok() {
            editor.saved();
            self.load_notes();
        }
        Self::report(result);
    }

    /// The note window: saves a moment after typing stops and on closing.
    pub(super) fn notes_dialog(&mut self, ctx: &egui::Context) {
        let Some(mut editor) = self.playlist_notes.editor.take() else {
            return;
        };
        if !self.nodes.iter().any(|n| n.id == editor.node) {
            return;
        }
        let large = Size::Large {
            default: egui::vec2(480.0, 360.0),
            min: egui::vec2(300.0, 200.0),
        };
        let mut typed = false;
        let status = editor.status();
        let answer = Popup::new(("notes", editor.node), &format!("Notes: {}", editor.title))
            .size(large)
            .cancel("Close")
            .enter(false)
            .show(ctx, |ui| {
                text::hint(ui, tr(status));
                egui::ScrollArea::vertical().show(ui, |ui| {
                    let field = egui::TextEdit::multiline(&mut editor.text)
                        .desired_width(f32::INFINITY)
                        .desired_rows(10)
                        .lock_focus(true);
                    typed = ui.add_sized(ui.available_size(), field).changed();
                });
            })
            .answer;
        let now = ctx.input(|i| i.time);
        if typed {
            editor.typed(now);
        }
        let closed = answer == Some(Answer::Cancel);
        if closed || editor.due(now) {
            self.save_note(&mut editor);
        } else if editor.pending() {
            ctx.request_repaint_after(Duration::from_millis(250));
        }
        if !closed {
            self.playlist_notes.editor = Some(editor);
        }
    }

    /// "Comment…" on the one selected track of the playlist.
    pub(super) fn open_comment_dialog(&mut self) {
        let [(row, id)] = self.selected_rows()[..] else {
            return;
        };
        if !self.comment_editable() {
            return;
        }
        let Some(&entry) = self.view_source.get(row) else {
            return;
        };
        let title = self.row(id).map_or_else(String::new, |t| t.title.clone());
        self.playlist_notes.comment_dialog = Some(CommentDialog {
            entry,
            title,
            text: self.comment_at(entry).to_owned(),
        });
    }

    pub(super) fn comment_dialog(&mut self, ctx: &egui::Context) {
        let Some(mut dialog) = self.playlist_notes.comment_dialog.take() else {
            return;
        };
        let answer = Popup::new("playlist-comment", "Comment")
            .cancel("Cancel")
            .primary("Save")
            .show(ctx, |ui| {
                popup::lead(ui, &format!("{} (this playlist only)", dialog.title));
                ui.add(egui::TextEdit::singleline(&mut dialog.text).desired_width(f32::INFINITY))
                    .request_focus();
            })
            .answer;
        match answer {
            Some(Answer::Primary) => {
                if let Some(text) = comment_commit(&dialog.text, self.comment_at(dialog.entry)) {
                    self.write_entry_comment(dialog.entry, &text);
                }
            }
            Some(Answer::Cancel) => {}
            Some(Answer::Extra(_)) | None => self.playlist_notes.comment_dialog = Some(dialog),
        }
    }
}

/// What the tests of the whole app do to the notes and comments, as the
/// windows would.
#[cfg(test)]
impl Browser {
    /// Types into the open note window; the pause is taken as over.
    pub(crate) fn type_note(&mut self, text: &str) {
        let editor = self.playlist_notes.editor.as_mut().expect("note window");
        editor.text = text.to_owned();
        editor.typed(f64::NEG_INFINITY);
    }

    pub(crate) fn note_window_open(&self) -> bool {
        self.playlist_notes.editor.is_some()
    }

    /// Edits the comment of the row `row` in its cell, as the column does.
    pub(crate) fn edit_comment_in_cell(&mut self, row: usize, text: &str) {
        let (id, entry) = (self.view[row], self.view_source[row]);
        self.start_comment_edit(id, entry);
        let mut edit = self.inline.take().expect("the cell opens");
        edit.text = text.to_owned();
        self.commit_edit(&edit);
    }

    /// Chooses "Comment…" on the row `row`: the entry and text it opens.
    pub(crate) fn comment_window_for(&mut self, row: usize) -> Option<(usize, String)> {
        self.selection.select(row);
        self.apply(super::table::Pending::EditComment);
        let dialog = self.playlist_notes.comment_dialog.as_ref()?;
        Some((dialog.entry, dialog.text.clone()))
    }

    pub(crate) fn comments_shown(&self) -> Vec<String> {
        self.view_source
            .iter()
            .map(|&e| self.comment_at(e).to_owned())
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn editor() -> NoteEditor {
        NoteEditor::new(1, "Set".into(), "plan".into())
    }

    #[test]
    fn the_note_saves_after_a_pause_in_typing() {
        let mut e = editor();
        assert_eq!(e.status(), "Saved");
        assert!(!e.due(100.0), "nothing typed");
        e.text.push_str(" B");
        e.typed(10.0);
        assert_eq!(e.status(), "Saving…");
        assert!(!e.due(10.3), "still typing");
        assert!(e.due(10.9));
        e.saved();
        assert_eq!(e.status(), "Saved");
        assert!(!e.due(99.0));
    }

    #[test]
    fn typing_back_to_the_saved_text_needs_no_save() {
        let mut e = editor();
        e.text = "plan  ".into();
        e.typed(1.0);
        assert!(!e.pending(), "trimming makes it the same");
        assert!(!e.due(9.0));
    }

    #[test]
    fn the_comment_column_is_for_regular_playlists_only() {
        assert!(column_available(true, false));
        assert!(!column_available(false, false));
        assert!(!column_available(true, true));
    }

    #[test]
    fn a_printed_list_adds_the_comment_column_when_there_are_comments() {
        use BrowserColumn::{PlaylistComment as C, Title};
        assert_eq!(print_columns(vec![Title, C], true, false), [Title, C]);
        assert_eq!(print_columns(vec![Title], true, true), [Title, C]);
        assert_eq!(print_columns(vec![Title], true, false), [Title]);
        assert_eq!(print_columns(vec![Title, C], false, true), [Title]);
    }

    #[test]
    fn a_comment_edit_writes_only_a_change() {
        assert_eq!(
            comment_commit("  drop\nhere ", ""),
            Some("drop here".into())
        );
        assert_eq!(comment_commit("same", "same"), None);
        assert_eq!(comment_commit("  ", ""), None);
        assert_eq!(comment_commit("", "old"), Some(String::new()));
    }

    #[test]
    fn the_search_finds_the_comment_of_the_entry() {
        let track = TrackRow {
            title: "Song".into(),
            ..TrackRow::default()
        };
        let cx = Context::default();
        let query = |text: &str| Query::parse_search(text).unwrap().unwrap();
        assert!(!search_hit(&query("sunrise"), &track, &cx, ""));
        assert!(search_hit(
            &query("sunrise"),
            &track,
            &cx,
            "Play at SUNRISE"
        ));
        assert!(search_hit(
            &query("song sunrise"),
            &track,
            &cx,
            "at sunrise"
        ));
        assert!(!search_hit(
            &query("other sunrise"),
            &track,
            &cx,
            "at sunrise"
        ));
        assert!(search_hit(
            &query("nothing | sunrise"),
            &track,
            &cx,
            "sunrise"
        ));
        assert!(search_hit(&query("song"), &track, &cx, ""));
    }
}
