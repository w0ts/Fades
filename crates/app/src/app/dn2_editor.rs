//! The Digitone II deck's editor in the app (`dn2::editor`): opened from
//! the deck's button, drawn with the app's windows, following the deck.
//! macOS and Windows, as the daemon's path; elsewhere the button never
//! shows.

use eframe::egui;

use crate::App;

#[cfg(any(target_os = "macos", windows))]
impl App {
    /// The deck's button: the editor of deck `deck`'s box, when it has one.
    pub(crate) fn open_dn2_editor(&mut self, deck: usize) {
        let Some(look) = self.dn2.look(deck) else {
            return;
        };
        if !crate::dn2::editor_rules::offered(&look) {
            return;
        }
        if let Some(id) = look.chosen {
            self.dn2_editor.open(deck, id);
        }
    }

    /// Follows the deck (the editor goes with it or its box) and draws the
    /// popup while it is open.
    pub(crate) fn dn2_editor_window(&mut self, ctx: &egui::Context) {
        let dn2 = &self.dn2;
        self.dn2_editor.follow(|d| dn2.look(d));
        let ready = self
            .dn2_editor
            .deck()
            .and_then(|d| self.dn2.look(d))
            .is_some_and(|look| crate::dn2::editor_rules::ready(&look));
        self.dn2_editor.show(ctx, ready);
    }
}

#[cfg(not(any(target_os = "macos", windows)))]
impl App {
    /// No editor here: the deck never offers it.
    #[expect(
        clippy::unused_self,
        reason = "the same call as where the editor exists, so the app calls it on every system"
    )]
    pub(crate) fn open_dn2_editor(&mut self, _deck: usize) {}

    /// No editor here: nothing to draw.
    #[expect(
        clippy::unused_self,
        reason = "the same call as where the editor exists, so the app calls it on every system"
    )]
    pub(crate) fn dn2_editor_window(&mut self, _ctx: &egui::Context) {}
}
