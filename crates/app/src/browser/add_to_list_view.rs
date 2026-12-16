//! Adding tracks to a playlist: the picker "Add to playlist…" opens, and
//! the one check every way of adding goes through (the picker, a drop on a
//! playlist or on a favorite): when the playlist holds some of the tracks
//! already, it asks first.

use eframe::egui::{self, vec2};
use fades_library::NodeKind;

use crate::i18n::tr;
use crate::modal::Ask;
use crate::toolkit::popup::{self, Answer, Popup, Size};
use crate::toolkit::{self, Icon};

use super::add_to_list::{Already, already};
use super::dialogs::BrowserAsk;
use super::table::clicked_outside;
use super::track_menu::matching;
use super::track_menu_view::ROW;
use super::{Browser, Source};

/// The picker's size when it opens, and the smallest it gets.
const PICKER_SIZE: egui::Vec2 = vec2(360.0, 420.0);
const PICKER_MIN: egui::Vec2 = vec2(260.0, 200.0);

/// The open picker: the tracks to add and the search typed.
#[derive(Debug, Clone, Default)]
pub(super) struct Picker {
    tracks: Vec<i64>,
    query: String,
    /// The frame it opened in: the click that opened it does not close it.
    opened: u64,
}

impl Browser {
    /// "Add to playlist…": the picker opens for the selected tracks.
    pub(super) fn open_playlist_picker(&mut self) {
        let tracks = self.resolve_selection();
        if tracks.is_empty() {
            return;
        }
        let opened = self
            .ctx
            .as_ref()
            .map_or(0, egui::Context::cumulative_frame_nr);
        self.add_picker = Some(Picker {
            tracks,
            query: String::new(),
            opened,
        });
    }

    /// The playlists tracks can be added to, each with its folders
    /// ("Folder / List"): shared read-only ones are left out.
    pub(super) fn addable_playlists(&self) -> Vec<(i64, String)> {
        self.nodes
            .iter()
            .filter(|n| n.kind == NodeKind::Playlist && !self.shared.entries_locked(n.id))
            .map(|n| {
                let path = crate::favorites::shown_path(&self.nodes, n.id);
                (n.id, path.unwrap_or_else(|| n.name.clone()))
            })
            .collect()
    }

    /// The picker: a search field and the playlists; a click on one adds
    /// the tracks to it; Esc, Cancel or a click outside closes it.
    pub(super) fn playlist_picker(&mut self, ctx: &egui::Context) {
        let Some(mut picker) = self.add_picker.take() else {
            return;
        };
        let lists = self.addable_playlists();
        let mut chosen = None;
        let mut layer = None;
        let answer = Popup::new("add-to-playlist", "Add to playlist")
            .size(Size::Large {
                default: PICKER_SIZE,
                min: PICKER_MIN,
            })
            .cancel("Cancel")
            .show(ctx, |ui| {
                layer = Some(ui.layer_id());
                chosen = picker_body(ui, &lists, &mut picker.query);
            })
            .answer;
        let outside = layer
            .and_then(|layer| ctx.memory(|m| m.area_rect(layer.id)))
            .is_some_and(|rect| clicked_outside(ctx, rect, picker.opened));
        match chosen {
            Some(node) => self.add_to_list(node, picker.tracks),
            None if answer == Some(Answer::Cancel) || outside => {}
            None => self.add_picker = Some(picker),
        }
    }

    /// Adds `tracks` (ids as a drag carries them) to playlist `node`.
    pub(crate) fn add_tracks_to_playlist(&mut self, node: i64, tracks: &[i64]) {
        if self.shared.entries_locked(node) {
            self.say_locked(node);
            return;
        }
        let tracks: Vec<i64> = tracks.iter().filter_map(|&id| self.resolve(id)).collect();
        self.add_to_list(node, tracks);
    }

    /// Adds `tracks` (of the collection) to playlist `node`, or asks first
    /// when it holds some of them already.
    pub(super) fn add_to_list(&mut self, node: i64, tracks: Vec<i64>) {
        if tracks.is_empty() {
            return;
        }
        match self.with_lib_value(|lib| lib.node_tracks(node)) {
            Ok(list) => match already(&tracks, &list) {
                None => self.add_now(node, &tracks),
                Some(found) => self.ask = Some(self.add_question(node, tracks, &found)),
            },
            Err(e) => Self::report(Err(e)),
        }
    }

    /// "Skip those" (when some are new; Enter) adds only the new tracks;
    /// "Add anyway" (a click only) adds every track.
    fn add_question(&self, node: i64, tracks: Vec<i64>, found: &Already) -> Ask<BrowserAsk> {
        let name = crate::favorites::shown_path(&self.nodes, node).unwrap_or_default();
        let ask = Ask::new("Add to playlist", found.text(&name)).cancel("Cancel");
        let ask = if found.can_skip() {
            let fresh = BrowserAsk::AddTracks(node, found.fresh.clone());
            ask.button("Skip those", fresh)
        } else {
            ask
        };
        ask.side("Add anyway", BrowserAsk::AddTracks(node, tracks))
    }

    /// Adds `tracks` to playlist `node` without asking.
    pub(super) fn add_now(&mut self, node: i64, tracks: &[i64]) {
        let result = self.with_lib(|lib| lib.add_to_playlist(node, tracks));
        Self::report(result);
        if self.source == Source::Node(node) {
            self.recompute();
        }
    }
}

/// The picker's search field and list; the playlist clicked, or the first
/// one found when Enter is pressed after a search.
fn picker_body(ui: &mut egui::Ui, lists: &[(i64, String)], query: &mut String) -> Option<i64> {
    let field = egui::TextEdit::singleline(query)
        .hint_text(tr("Search"))
        .desired_width(f32::INFINITY);
    ui.add(field).request_focus();
    let found = matching(lists, query);
    let mut chosen = None;
    if !query.trim().is_empty() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
        chosen = found.first().map(|(node, _)| *node);
    }
    if found.is_empty() {
        let none = if lists.is_empty() {
            "No playlists"
        } else {
            "No playlist matches"
        };
        popup::hint(ui, none);
    }
    egui::ScrollArea::vertical()
        .id_salt("add-to-playlist-list")
        .auto_shrink([false, false])
        .show(ui, |ui| {
            let width = ui.available_width();
            for (node, name) in found {
                let button = toolkit::Button::icon_text(Icon::Plus, name)
                    .left()
                    .size(vec2(width, ROW));
                if ui.add(button).clicked() {
                    chosen = Some(*node);
                }
            }
        });
    chosen
}

#[cfg(test)]
impl Browser {
    pub(crate) fn playlist_picker_open(&self) -> bool {
        self.add_picker.is_some()
    }

    /// The open picker's tracks (tests).
    pub(crate) fn playlist_picker_tracks(&self) -> Vec<i64> {
        self.add_picker
            .as_ref()
            .map_or_else(Vec::new, |p| p.tracks.clone())
    }

    /// A click on the playlist `node` in the open picker (tests).
    pub(crate) fn pick_in_picker(&mut self, node: i64) {
        if let Some(picker) = self.add_picker.take() {
            self.add_to_list(node, picker.tracks);
        }
    }
}

#[cfg(test)]
mod tests {
    use fades_library::NodeKind;

    use super::super::list_ui_tests::browser;
    use super::*;

    #[test]
    fn a_drop_on_a_favorite_playlist_holding_a_track_asks_first() {
        let mut b = browser();
        let ids = b.view.clone();
        let list = b
            .library()
            .unwrap()
            .create_node(None, NodeKind::Playlist, "Warm Up", None)
            .unwrap();
        b.refresh();
        let target = Some(Source::Node(list));
        b.drop_on_favorite(0, target.as_ref(), &ids[..1]);
        assert!(b.ask.is_none(), "new: added at once");
        assert_eq!(b.library().unwrap().node_tracks(list).unwrap(), &ids[..1]);

        b.drop_on_favorite(0, target.as_ref(), &ids);
        assert!(b.ask.is_some(), "one of them is there already");
        assert_eq!(b.library().unwrap().node_tracks(list).unwrap(), &ids[..1]);
        b.answer(BrowserAsk::AddTracks(list, vec![ids[1]]));
        assert_eq!(b.library().unwrap().node_tracks(list).unwrap(), ids);
    }

    #[test]
    fn the_picker_offers_editable_playlists_with_their_folders() {
        let mut b = browser();
        let lib = b.library().unwrap();
        let gigs = lib
            .create_node(None, NodeKind::Folder, "Gigs", None)
            .unwrap();
        let peak = lib
            .create_node(Some(gigs), NodeKind::Playlist, "Peak", None)
            .unwrap();
        lib.create_node(None, NodeKind::Smartlist, "All", Some("$TITLE % \"\""))
            .unwrap();
        b.refresh();
        assert_eq!(b.addable_playlists(), [(peak, "Gigs / Peak".to_owned())]);
    }
}
