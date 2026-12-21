use crate::toolkit::Type;
use crate::widgets::StyledMenu;
use eframe::egui::{self, RichText, TextEdit, Ui};
use fades_library::NodeKind;

use crate::i18n::tr;
use crate::theme;

use super::{
    Browser, NextDrag, NodeDrag, SetDrag, Source, SourceDrag, TargetDrag, TrackDrag, TreeItemDrag,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct FavoriteDrag(pub usize);

/// A search dragged from the search box.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct SearchDrag(pub String);

pub(super) const SEARCH_HELP: &str = "Words are looked for in every attribute; a space means AND.\n\
    [ATTRIBUTE OPERATOR] VALUE, joined with & (and) or | (or).\n\
    Attributes: $ALL $ARTIST $TITLE $GENRE $FILENAME $RELEASE $LABEL $COMMENT $RATING \
    $REMIXER $PRODUCER $BITRATE $BPM $KEY…\n\
    Operators: == <> > < >= <= % (contains) !% ~ (around)\n\
    Quote values with several words: $ARTIST == \"Sonic Mayhem\"";

pub(super) const SEARCH_HISTORY: usize = 10;

/// Side of the clear button's square: a fingertip on iOS, at least 36 pt.
fn clear_button_size() -> f32 {
    if cfg!(target_os = "ios") { 36.0 } else { 20.0 }
}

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
            let clear = if self.search.is_empty() {
                0.0
            } else {
                clear_button_size()
            };
            let search = ui.add(
                TextEdit::singleline(&mut self.search)
                    .hint_text(tr("🔍  Search"))
                    .desired_width(ui.available_width())
                    .align(egui::Align2::LEFT_CENTER)
                    .margin(egui::Margin {
                        left: 6,
                        right: 6 + clear as i8,
                        top: 4,
                        bottom: 4,
                    }),
            );
            if clear > 0.0 && Self::clear_button(ui, &search, clear) {
                self.search.clear();
                self.recompute();
                search.request_focus();
            }
            if std::mem::take(&mut self.find) {
                self.focus_search(&search);
            }
            #[cfg(test)]
            {
                self.drawn.search = search.rect;
            }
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

    /// Puts the keyboard in the search field, its text selected: typing
    /// replaces it. A folded left pane opens.
    pub(crate) fn find(&mut self) {
        self.open_sources();
        self.find = true;
    }

    fn focus_search(&self, field: &egui::Response) {
        use egui::text::{CCursor, CCursorRange};
        field.request_focus();
        let mut state = TextEdit::load_state(&field.ctx, field.id).unwrap_or_default();
        let end = CCursor::new(self.search.chars().count());
        let all = CCursorRange::two(CCursor::new(0), end);
        state.cursor.set_char_range(Some(all));
        state.store(&field.ctx, field.id);
    }

    /// The x at the right end of the search field, shown while it has text.
    /// True when it was clicked.
    fn clear_button(ui: &mut Ui, field: &egui::Response, size: f32) -> bool {
        let at = egui::Rect::from_min_size(
            egui::pos2(
                field.rect.right() - size,
                field.rect.center().y - size / 2.0,
            ),
            egui::vec2(size, size),
        );
        ui.put(
            at,
            egui::Button::new(
                RichText::new("✕")
                    .size(Type::CAPTION)
                    .color(theme::get(ui.ctx()).text_dim),
            )
            .frame(false),
        )
        .on_hover_text(tr("Clear the search"))
        .clicked()
    }

    /// The follow hint, in the main status bar (the list's track count,
    /// playing time and size are not shown there).
    pub(crate) fn list_status(&mut self, ui: &mut Ui) {
        self.master_hint(ui);
    }

    /// Outside macOS (where the menu bar has them), the import buttons, in
    /// the main status bar's right part (drawn right to left), only while
    /// the library is empty; with tracks they are in the Collections menu
    /// ([`Self::import_menu`]).
    #[cfg(not(target_os = "macos"))]
    pub(crate) fn import_buttons(&mut self, ui: &mut Ui) {
        if !self.rows.is_empty() {
            return;
        }
        if crate::widgets::menu_item(ui, tr("Export Collection…")).clicked() {
            self.export_collection();
        }
        if crate::widgets::menu_item(ui, tr("Import Collection…")).clicked() {
            self.import_collection();
        }
        if crate::widgets::menu_item(ui, tr("Import NML…")).clicked() {
            self.import_nml();
        }
        if ui
            .button(tr("Import Library XML…"))
            .on_hover_text(tr(super::LIBRARY_XML_HINT))
            .clicked()
        {
            self.import_library_xml();
        }
    }

    /// Outside macOS, the same entries in the Collections menu, top down;
    /// each closes the menu.
    #[cfg(not(target_os = "macos"))]
    pub(super) fn import_menu(&mut self, ui: &mut Ui) {
        if crate::widgets::menu_item(ui, tr("Import Library XML…"))
            .on_hover_text(tr(super::LIBRARY_XML_HINT))
            .clicked()
        {
            self.import_library_xml();
            ui.close();
        }
        if crate::widgets::menu_item(ui, tr("Import NML…")).clicked() {
            self.import_nml();
            ui.close();
        }
        if crate::widgets::menu_item(ui, tr("Import Collection…")).clicked() {
            self.import_collection();
            ui.close();
        }
        if crate::widgets::menu_item(ui, tr("Export Collection…")).clicked() {
            self.export_collection();
            ui.close();
        }
    }

    /// What was dropped on favorite `slot` (`target`: its list, `next`: it
    /// is the Next entry): a favorite swaps places, a list is kept there,
    /// tracks are added to a list that takes them.
    fn favorite_drops(
        &mut self,
        slot: usize,
        response: &egui::Response,
        target: Option<&Source>,
        next: bool,
    ) {
        if let Some(from) = crate::widgets::released::<FavoriteDrag>(response) {
            self.favorites.swap(from.0, slot);
        }
        self.drop_list_on_favorite(slot, response);
        if let Some(drag) = crate::widgets::released::<TrackDrag>(response)
            && !next
        {
            self.drop_on_favorite(slot, target, &drag.tracks);
        }
    }

    /// An iPad's bar: the button that folds the sources pane away.
    fn ipad_fold(&mut self, ui: &mut Ui, size: egui::Vec2) {
        let (label, hint) = if self.touch.sources_hidden {
            (">", "Show sources")
        } else {
            ("<", "Hide sources")
        };
        if ui
            .add_sized(size, egui::Button::new(label))
            .on_hover_text(tr(hint))
            .clicked()
        {
            self.touch.peek_until = None;
            self.touch.sources_hidden = !self.touch.sources_hidden;
        }
    }

    /// An iPad's bar in Next: Cards, in the place of the last favorite.
    fn ipad_cards(&mut self, ui: &mut Ui, size: egui::Vec2) {
        let cards = egui::Button::new(tr("Cards"))
            .selected(!self.touch.bar_hidden)
            .truncate();
        let response = ui.add_sized(size, cards).on_hover_text(tr(
            "Show or hide the matching cards and the buttons over the list",
        ));
        self.touch.ipad.cards_clicked |= response.clicked();
    }

    /// The favorites in a row: the first `shown` of them (a touch screen
    /// shows fewer, as tall as a finger needs).
    pub(super) fn favorites_bar(&mut self, ui: &mut Ui, shown: usize) {
        use crate::favorites::SLOTS;
        self.favorites.resize(SLOTS, String::new());
        let t = theme::get(ui.ctx());
        let count = shown.clamp(1, SLOTS);
        let height = if count < SLOTS { 30.0 } else { 20.0 };
        // An iPad's bar: the fold first and, in Next (the only list with
        // matching cards), Cards in place of the last favorite.
        let ipad = self.touch.ipad.on;
        let cards = ipad && self.matching();
        let fold = if ipad { 34.0 } else { 0.0 };
        let cells = count as f32;
        let width = ((ui.available_width() - fold - 4.0 * cells + if ipad { 0.0 } else { 4.0 })
            / cells)
            .max(40.0);
        let mut show = None;
        // A row of one fixed height, so the fold, the favorites and Cards share a line.
        let row = egui::vec2(ui.available_width(), height);
        ui.allocate_ui_with_layout(row, egui::Layout::left_to_right(egui::Align::Min), |ui| {
            ui.spacing_mut().item_spacing.x = 4.0;
            if ipad {
                self.ipad_fold(ui, egui::vec2(fold, height));
            }
            for slot in 0..count {
                if cards && slot + 1 == count {
                    self.ipad_cards(ui, egui::vec2(width, height));
                    continue;
                }
                let target = self.favorite_source(&self.favorites[slot]);
                // Next, a page, a fold or a collection: opened, never given tracks.
                let next = self.favorite_is_next(&self.favorites[slot])
                    || self.favorite_fixed(&self.favorites[slot]);
                let name = self.favorite_label(&self.favorites[slot]);
                let selected = self.favorite_shown(&self.favorites[slot]);
                let text = if name.is_empty() {
                    "·".to_owned()
                } else {
                    name
                };
                // Filled slots take the theme's text colour, so hovering inverts it.
                let text = RichText::new(text).size(Type::CAPTION);
                let text = if target.is_some() || next {
                    text
                } else {
                    text.color(t.text_dim)
                };
                let response = ui
                    .add_sized(
                        egui::vec2(width, height),
                        egui::Button::new(text)
                            .selected(selected)
                            .truncate(),
                    )
                    .interact(egui::Sense::drag())
                    .on_hover_text(tr(
                        "Drop a list of the sidebar here, or tracks to add them. Drag a favorite onto another to swap them",
                    ));
                let favorite = fades_control::Action::BrowserFavorite { slot };
                crate::learn_mode::tag(ui, response.rect, favorite);
                if !self.favorites[slot].is_empty() {
                    response.dnd_set_drag_payload(FavoriteDrag(slot));
                }
                if response.clicked() && (target.is_some() || next) {
                    show = Some(slot);
                }
                let list = list_hovers(&response, slot);
                let tracks = response.dnd_hover_payload::<TrackDrag>().is_some()
                    && !next
                    && self.takes_tracks(target.as_ref());
                if list || tracks {
                    ui.painter().rect_stroke(
                        response.rect,
                        2.0,
                        egui::Stroke::new(2.0, t.accent),
                        egui::StrokeKind::Inside,
                    );
                }
                self.favorite_drops(slot, &response, target.as_ref(), next);
                response.styled_menu(|ui| {
                    let shown = self.shown_slot();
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

    /// A list, a search or the Next entry dropped on a favorite keeps it there.
    fn drop_list_on_favorite(&mut self, slot: usize, response: &egui::Response) {
        if crate::widgets::released::<NextDrag>(response).is_some() {
            crate::favorites::NEXT_SLOT.clone_into(&mut self.favorites[slot]);
        }
        let dropped = if let Some(drag) = crate::widgets::released::<NodeDrag>(response) {
            Some(Source::Node(drag.0))
        } else if let Some(drag) = crate::widgets::released::<SetDrag>(response) {
            Some(Source::Set(drag.0))
        } else {
            crate::widgets::released::<SourceDrag>(response).map(|drag| drag.0.clone())
        };
        if let Some(path) = dropped.and_then(|s| self.favorite_slot(&s)) {
            self.favorites[slot] = path;
        }
        if let Some(drag) = crate::widgets::released::<SearchDrag>(response) {
            self.favorites[slot] = crate::favorites::search_slot(&drag.0);
        }
        let target = if let Some(drag) = crate::widgets::released::<TargetDrag>(response) {
            Some(drag.0.clone())
        } else {
            crate::widgets::released::<TreeItemDrag>(response)
                .and_then(|drag| crate::favorites::of_item(drag.0))
        };
        if let Some(path) = target.and_then(|t| crate::favorites::encode(&self.nodes, &t)) {
            self.favorites[slot] = path;
        }
    }

    /// Name and icon of a list being dragged, for the drag preview.
    pub(super) fn dragged_list(&self, ctx: &egui::Context) -> Option<super::table::DraggedList> {
        use egui::DragAndDrop;
        if DragAndDrop::has_payload_of_type::<NextDrag>(ctx) {
            return Some(super::table::DraggedList {
                text: self.favorite_label(crate::favorites::NEXT_SLOT),
                favorite: false,
            });
        }
        let (source, slot) = if let Some(d) = DragAndDrop::payload::<NodeDrag>(ctx) {
            (Some(Source::Node(d.0)), None)
        } else if let Some(d) = DragAndDrop::payload::<SetDrag>(ctx) {
            (Some(Source::Set(d.0)), None)
        } else if let Some(d) = DragAndDrop::payload::<SourceDrag>(ctx) {
            (Some(d.0.clone()), None)
        } else if let Some(target) = dragged_target(ctx) {
            let text = self.favorite_label(&crate::favorites::encode(&self.nodes, &target)?);
            return (!text.is_empty()).then_some(super::table::DraggedList {
                text,
                favorite: false,
            });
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
            Some(Source::Node(id)) => {
                self.nodes
                    .iter()
                    .any(|n| n.id == *id && n.kind == NodeKind::Playlist)
                    && !self.shared.entries_locked(*id)
            }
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
            Some(Source::Node(id)) => {
                self.add_to_list(*id, tracks);
                Ok(())
            }
            Some(_) => Ok(()),
            None => {
                let created = self.with_lib_value(|lib| {
                    let name = lib.unique_node_name(None, "New Playlist")?;
                    let id = lib.create_node(None, NodeKind::Playlist, &name, None)?;
                    lib.add_to_playlist(id, &tracks)?;
                    Ok(id)
                });
                created.map(|id| {
                    self.refresh_changed(&[]);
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

/// Whether what hovers over favorite `slot` is something it can keep: a
/// list, a search, Next, a page or a pane item that opens something, or
/// another favorite.
fn list_hovers(response: &egui::Response, slot: usize) -> bool {
    response.dnd_hover_payload::<NodeDrag>().is_some()
        || response.dnd_hover_payload::<NextDrag>().is_some()
        || response.dnd_hover_payload::<SetDrag>().is_some()
        || response.dnd_hover_payload::<SourceDrag>().is_some()
        || response.dnd_hover_payload::<SearchDrag>().is_some()
        || response.dnd_hover_payload::<TargetDrag>().is_some()
        || response
            .dnd_hover_payload::<TreeItemDrag>()
            .is_some_and(|d| crate::favorites::of_item(d.0).is_some())
        || response
            .dnd_hover_payload::<FavoriteDrag>()
            .is_some_and(|from| from.0 != slot)
}

/// What a dragged row that is no list opens: a page, a collection, a
/// header of the pane.
fn dragged_target(ctx: &egui::Context) -> Option<crate::favorites::Target> {
    use egui::DragAndDrop;
    if let Some(d) = DragAndDrop::payload::<TargetDrag>(ctx) {
        return Some(d.0.clone());
    }
    crate::favorites::of_item(DragAndDrop::payload::<TreeItemDrag>(ctx)?.0)
}
