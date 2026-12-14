//! The small buttons on the border between the library's left pane and the
//! list, at its top: one folds the pane away and brings it back, one shows
//! or hides the Next area's cards, one the favorites. A touch
//! screen's library has these elsewhere (the phone's column, the iPad's
//! favorites bar).

use eframe::egui::{self, Pos2, Rect, Ui, pos2, vec2};

use super::{Browser, BrowserAction};
use crate::i18n::tr;
use crate::toolkit::{
    self, Icon,
    button::{TAB, TAB_GAP},
};

/// What the fold button shows and says, wherever it stands.
pub(crate) fn fold_look(folded: bool) -> (Icon, &'static str) {
    if folded {
        (Icon::ChevronRight, "Show sources")
    } else {
        (Icon::ChevronLeft, "Hide sources")
    }
}

/// The three tabs, one under the other with a small gap, centred across
/// `top`: the fold, the cards, the favorites.
fn tab_rects(top: Pos2) -> [Rect; 3] {
    let first = Rect::from_min_size(pos2(top.x - TAB.x / 2.0, top.y), TAB);
    std::array::from_fn(|i| first.translate(vec2(0.0, i as f32 * (TAB.y + TAB_GAP))))
}

impl Browser {
    /// Draws the tabs over both panes, centred on `top`. Called once the
    /// panes are drawn, so they lie on top and take their own clicks.
    pub(super) fn border_tabs(&mut self, ui: &mut Ui, top: Pos2) {
        let [fold, cards, favorites] = tab_rects(top);
        self.tabs_area = Some(fold.union(favorites));
        #[cfg(test)]
        {
            self.drawn.tabs = Some([fold, cards, favorites]);
        }
        let area = egui::UiBuilder::new()
            .id_salt("border tabs")
            .max_rect(fold.union(favorites));
        let ui = &mut ui.new_child(area);
        let (icon, hint) = fold_look(self.sources_hidden());
        let button = toolkit::Button::icon(icon).size(TAB);
        if ui.put(fold, button).on_hover_text(tr(hint)).clicked() {
            self.toggle_sources();
        }
        let button = toolkit::Button::icon(Icon::Cards)
            .lit(self.matches_bar_shown())
            .size(TAB);
        let hint = tr("Show or hide the matching cards over the list");
        if ui.put(cards, button).on_hover_text(hint).clicked() {
            self.tree_actions.push(BrowserAction::ToggleCards);
        }
        let button = toolkit::Button::icon(Icon::Star)
            .lit(self.panes.favorites)
            .size(TAB);
        let hint = tr("Show or hide the favorites over the list");
        if ui.put(favorites, button).on_hover_text(hint).clicked() {
            self.tree_actions.push(BrowserAction::ToggleFavorites);
        }
    }
}
