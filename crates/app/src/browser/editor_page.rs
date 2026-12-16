//! The Track Editor's place in the browser: its entry, last in the left
//! pane, and the right pane it takes while open (the app draws the page
//! there, as it does an add-on's). A deck's cover dropped on the entry
//! opens the page with that deck's track.

use eframe::egui::{self, Ui};

use crate::i18n::tr;
use crate::sample_view::DeckDrag;

use super::{Browser, BrowserAction, TreeNode};

/// Whether the page shows, and where this frame.
#[derive(Debug, Default)]
pub struct EditorPage {
    pub(super) open: bool,
    pub(super) rect: Option<egui::Rect>,
    /// The editor's deck plays: the entry carries a dot.
    playing: bool,
}

impl Browser {
    /// Shows the Track Editor in place of the track list.
    pub fn open_editor_page(&mut self) {
        self.addon_page = None;
        self.retag.page = false;
        self.dupes.page = false;
        self.sets_page = false;
        self.suggestions.open = false;
        self.editor_page.open = true;
    }

    pub fn editor_page_open(&self) -> bool {
        self.editor_page.open
    }

    /// Back to the track list.
    pub fn close_editor_page(&mut self) {
        self.editor_page.open = false;
    }

    /// Where the page goes this frame, while it shows.
    pub fn editor_place(&self) -> Option<egui::Rect> {
        self.editor_page.rect.filter(|_| self.editor_page.open)
    }

    pub fn set_editor_playing(&mut self, playing: bool) {
        self.editor_page.playing = playing;
    }

    /// The Track Editor's entry, last of the pages: a click opens the page,
    /// a deck's cover dropped on it opens the page with that deck's track.
    pub(super) fn editor_entry(&mut self, ui: &mut Ui) {
        if !self.shown(TreeNode::TrackEditor) {
            return;
        }
        let playing = self.editor_page.playing;
        let label = if playing {
            format!("{} •", tr("Track Editor"))
        } else {
            tr("Track Editor").to_owned()
        };
        let mark = Some(crate::widgets::Mark::Icon(crate::toolkit::Icon::Beats));
        let entry =
            crate::widgets::tree_item_mark(ui, self.lit() == super::lit::Lit::Editor, mark, playing, label)
                .on_hover_text(tr(
                    "Edit a track's beatgrid, helpers and cue points on a deck of its own. Drop a deck's cover here to edit its track.",
                ));
        super::tree_items::carries(&entry, TreeNode::TrackEditor);
        if entry.clicked() {
            self.open_editor_page();
        }
        if let Some(drag) = crate::widgets::released::<DeckDrag>(&entry) {
            self.open_editor_page();
            self.tree_actions
                .push(BrowserAction::EditDeckInTrackEditor(drag.0));
        }
        if entry.dnd_hover_payload::<DeckDrag>().is_some() {
            let accent = crate::theme::get(ui.ctx()).accent;
            ui.painter().rect_stroke(
                entry.rect,
                0.0,
                egui::Stroke::new(1.0, accent),
                egui::StrokeKind::Inside,
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_page_at_a_time() {
        let mut b = Browser::with_library(
            fades_library::Library::open_in_memory().map_err(|e| e.to_string()),
        );
        b.open_tagging_page();
        b.open_editor_page();
        assert!(b.editor_page_open());
        assert!(b.editor_place().is_none(), "placed once drawn");
        assert!(!b.retag.page);
        b.open_tagging_page();
        assert!(!b.editor_page_open(), "the tagging page takes its place");
        b.open_editor_page();
        b.show(super::super::Source::Collection);
        assert!(!b.editor_page_open(), "a list takes its place");
        b.open_editor_page();
        b.set_hidden_nodes(&[TreeNode::TrackEditor]);
        assert!(!b.editor_page_open(), "a hidden entry closes its page");
    }
}
