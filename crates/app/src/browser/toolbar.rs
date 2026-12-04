use eframe::egui::{self, RichText, TextEdit, Ui};
use fades_library::{NodeKind, TrackRow};

use crate::i18n::tr;
use crate::theme;

use super::{Browser, NodeDrag, SetDrag, Source, SourceDrag, TrackDrag};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct FavoriteDrag(pub usize);

/// A search dragged from the search box.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct SearchDrag(pub String);

/// Like `dnd_release_payload`, but leaves a payload of another type for the
/// widget it is meant for: egui drops it otherwise.
fn released<T: std::any::Any + Send + Sync>(
    response: &egui::Response,
) -> Option<std::sync::Arc<T>> {
    egui::DragAndDrop::has_payload_of_type::<T>(&response.ctx)
        .then(|| response.dnd_release_payload::<T>())
        .flatten()
}

pub(super) fn list_statistics(rows: &[&TrackRow]) -> String {
    let seconds: f64 = rows.iter().filter_map(|t| t.duration_s).sum();
    let kib: u64 = rows.iter().filter_map(|t| t.filesize_kib).sum();
    let s = seconds.round() as u64;
    let time = if s >= 3600 {
        format!("{}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60)
    } else {
        format!("{}:{:02}", s / 60, s % 60)
    };
    let size = if kib >= 1024 * 1024 {
        format!("{:.1} GB", kib as f64 / (1024.0 * 1024.0))
    } else {
        format!("{:.1} MB", kib as f64 / 1024.0)
    };
    format!("{} tracks · {time} · {size}", rows.len())
}

pub(super) const SEARCH_HELP: &str = "Words are looked for in every attribute; a space means AND.\n\
    [ATTRIBUTE OPERATOR] VALUE, joined with & (and) or | (or).\n\
    Attributes: $ALL $ARTIST $TITLE $GENRE $FILENAME $RELEASE $LABEL $COMMENT $RATING \
    $REMIXER $PRODUCER $BITRATE $BPM $KEY…\n\
    Operators: == <> > < >= <= % (contains) !% ~ (around)\n\
    Quote values with several words: $ARTIST == \"Sonic Mayhem\"";

pub(super) const SEARCH_HISTORY: usize = 10;

impl Browser {
    /// The search box, at the top of the library's left pane. The handle
    /// beside it drags the search onto a favorite.
    pub(super) fn search_box(&mut self, ui: &mut Ui) {
        let t = theme::get(ui.ctx());
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 2.0;
            let handle = ui
                .add(
                    egui::Button::new("⠿")
                        .small()
                        .frame(false)
                        .sense(egui::Sense::click_and_drag()),
                )
                .on_hover_text(tr("Drag this search onto a favorite to keep it"));
            if !self.search.trim().is_empty() {
                handle.dnd_set_drag_payload(SearchDrag(self.search.trim().to_owned()));
            }
            let history = ui
                .add_enabled(
                    !self.search_history.is_empty(),
                    egui::Button::new("▾").small(),
                )
                .on_hover_text(tr("Search history"));
            egui::Popup::menu(&history).show(|ui| {
                for past in self.search_history.clone() {
                    if ui.button(&past).clicked() {
                        self.search = past;
                        self.recompute();
                        ui.close();
                    }
                }
            });
            let search = ui.add(
                TextEdit::singleline(&mut self.search)
                    .hint_text(tr("🔍  Search"))
                    .desired_width(ui.available_width())
                    .margin(egui::Margin::symmetric(6, 4)),
            );
            let search = search.on_hover_text(SEARCH_HELP);
            if search.changed() {
                self.recompute();
            }
            if search.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                self.remember_search();
            }
        });
        if let Some(e) = &self.search_error {
            ui.colored_label(t.danger, format!("Search: {e}"))
                .on_hover_text(SEARCH_HELP);
        }
    }

    /// The line under the track list: what the list holds, the follow hint
    /// and, outside macOS (where the menu bar has them), the import buttons.
    pub(super) fn status_bar(&mut self, ui: &mut Ui) {
        let t = theme::get(ui.ctx());
        ui.horizontal(|ui| {
            let rows: Vec<&TrackRow> = self.view.iter().filter_map(|&id| self.row(id)).collect();
            ui.label(
                RichText::new(list_statistics(&rows))
                    .size(11.0)
                    .color(t.text_dim),
            )
            .on_hover_text(tr(
                "Tracks, total playing time and total size of the list shown",
            ));
            self.master_hint(ui);
            #[cfg(not(target_os = "macos"))]
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.button(tr("Export Collection…")).clicked() {
                    self.export_collection();
                }
                if ui.button(tr("Import Collection…")).clicked() {
                    self.import_collection();
                }
                if ui.button(tr("Import NML…")).clicked() {
                    self.import_nml();
                }
                if ui
                    .button(tr("Import Library XML…"))
                    .on_hover_text(tr(super::LIBRARY_XML_HINT))
                    .clicked()
                {
                    self.import_library_xml();
                }
            });
        });
    }

    pub(super) fn favorites_bar(&mut self, ui: &mut Ui) {
        use crate::favorites::SLOTS;
        self.favorites.resize(SLOTS, String::new());
        let t = theme::get(ui.ctx());
        let width = ((ui.available_width() - 4.0 * (SLOTS as f32 - 1.0)) / SLOTS as f32).max(40.0);
        let mut show = None;
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 4.0;
            for slot in 0..SLOTS {
                let target = self.favorite_source(&self.favorites[slot]);
                let name = self.favorite_label(&self.favorites[slot]);
                let selected = self.favorite_shown(&self.favorites[slot]);
                let text = if name.is_empty() {
                    "·".to_owned()
                } else {
                    name
                };
                // Filled slots take the theme's text colour, so hovering inverts it.
                let text = RichText::new(text).size(11.0);
                let text = if target.is_some() {
                    text
                } else {
                    text.color(t.text_dim)
                };
                let response = ui
                    .add_sized(
                        egui::vec2(width, 20.0),
                        egui::Button::new(text)
                            .selected(selected)
                            .truncate(),
                    )
                    .interact(egui::Sense::drag())
                    .on_hover_text(tr(
                        "Drop a list of the sidebar here, or tracks to add them. Drag a favorite onto another to swap them",
                    ));
                if !self.favorites[slot].is_empty() {
                    response.dnd_set_drag_payload(FavoriteDrag(slot));
                }
                if response.clicked() && target.is_some() {
                    show = Some(slot);
                }
                let list = response.dnd_hover_payload::<NodeDrag>().is_some()
                    || response.dnd_hover_payload::<SetDrag>().is_some()
                    || response.dnd_hover_payload::<SourceDrag>().is_some()
                    || response.dnd_hover_payload::<SearchDrag>().is_some()
                    || response
                        .dnd_hover_payload::<FavoriteDrag>()
                        .is_some_and(|from| from.0 != slot);
                let tracks = response.dnd_hover_payload::<TrackDrag>().is_some()
                    && self.takes_tracks(target.as_ref());
                if list || tracks {
                    ui.painter().rect_stroke(
                        response.rect,
                        2.0,
                        egui::Stroke::new(2.0, t.accent),
                        egui::StrokeKind::Inside,
                    );
                }
                if let Some(from) = released::<FavoriteDrag>(&response) {
                    self.favorites.swap(from.0, slot);
                }
                let dropped = if let Some(drag) = released::<NodeDrag>(&response) {
                    Some(Source::Node(drag.0))
                } else if let Some(drag) = released::<SetDrag>(&response) {
                    Some(Source::Set(drag.0))
                } else {
                    released::<SourceDrag>(&response).map(|drag| drag.0.clone())
                };
                if let Some(path) = dropped.and_then(|s| self.favorite_slot(&s)) {
                    self.favorites[slot] = path;
                }
                if let Some(drag) = released::<SearchDrag>(&response) {
                    self.favorites[slot] = crate::favorites::search_slot(&drag.0);
                }
                if let Some(drag) = released::<TrackDrag>(&response) {
                    self.drop_on_favorite(slot, target.as_ref(), &drag.tracks);
                }
                response.context_menu(|ui| {
                    let shown = self.favorite_slot(&self.source);
                    if ui
                        .add_enabled(shown.is_some(), egui::Button::new(tr("Use the list shown")))
                        .clicked()
                    {
                        if let Some(path) = shown {
                            self.favorites[slot] = path;
                        }
                        ui.close();
                    }
                    if ui.button(tr("Clear")).clicked() {
                        self.favorites[slot].clear();
                        ui.close();
                    }
                });
            }
        });
        if let Some(slot) = show {
            let slot = self.favorites[slot].clone();
            self.show_favorite(&slot);
        }
    }

    /// Name and icon of a list being dragged, for the drag preview.
    pub(super) fn dragged_list(&self, ctx: &egui::Context) -> Option<super::table::DraggedList> {
        use egui::DragAndDrop;
        let (source, slot) = if let Some(d) = DragAndDrop::payload::<NodeDrag>(ctx) {
            (Some(Source::Node(d.0)), None)
        } else if let Some(d) = DragAndDrop::payload::<SetDrag>(ctx) {
            (Some(Source::Set(d.0)), None)
        } else if let Some(d) = DragAndDrop::payload::<SourceDrag>(ctx) {
            (Some(d.0.clone()), None)
        } else {
            (None, Some(DragAndDrop::payload::<FavoriteDrag>(ctx)?.0))
        };
        let slot = match (&source, slot) {
            (Some(source), _) => self.favorite_slot(source)?,
            (None, Some(slot)) => self.favorites.get(slot)?.clone(),
            (None, None) => return None,
        };
        let text = self.favorite_label(&slot);
        (!text.is_empty()).then_some(super::table::DraggedList {
            text,
            favorite: source.is_none(),
        })
    }

    fn takes_tracks(&self, target: Option<&Source>) -> bool {
        match target {
            Some(Source::Node(id)) => self
                .nodes
                .iter()
                .any(|n| n.id == *id && n.kind == NodeKind::Playlist),
            Some(_) => false,
            None => true,
        }
    }

    pub(super) fn drop_on_favorite(
        &mut self,
        slot: usize,
        target: Option<&Source>,
        tracks: &[i64],
    ) {
        if !self.takes_tracks(target) {
            return;
        }
        let tracks: Vec<i64> = tracks.iter().filter_map(|&id| self.resolve(id)).collect();
        let result = match target {
            Some(Source::Node(id)) => self.with_lib(|lib| lib.add_to_playlist(*id, &tracks)),
            Some(_) => Ok(()),
            None => {
                let created = self.with_lib_value(|lib| {
                    let name = lib.unique_node_name(None, "New Playlist")?;
                    let id = lib.create_node(None, NodeKind::Playlist, &name, None)?;
                    lib.add_to_playlist(id, &tracks)?;
                    Ok(id)
                });
                created.map(|id| {
                    self.refresh();
                    if let Some(path) = crate::favorites::node_path(&self.nodes, id) {
                        self.favorites[slot] = path;
                    }
                })
            }
        };
        Self::report(result);
        self.recompute();
    }

    pub(super) fn remember_search(&mut self) {
        let search = self.search.trim().to_owned();
        if search.is_empty() {
            return;
        }
        self.search_history.retain(|s| *s != search);
        self.search_history.insert(0, search);
        self.search_history.truncate(SEARCH_HISTORY);
    }
}
