//! The custom waveform palette's editor: its low, mid and high colours, in
//! a window of its own, opened by Custom in the waveform's right-click menu.
//! The colours are the settings' (`Settings::wave_custom`), kept as saved.

use eframe::egui;

use crate::prefs::Settings;
use crate::toolkit::popup::{self, Answer, Popup, Size};

/// Whether the editor is open.
#[derive(Debug, Default)]
pub struct PaletteEditor {
    pub open: bool,
}

impl PaletteEditor {
    /// The window, every frame while open; the colours change in `s`.
    pub fn window(&mut self, ctx: &egui::Context, s: &mut Settings) {
        if !self.open {
            return;
        }
        let shown = Popup::new("custom-palette", "Custom palette")
            .size(Size::Small)
            .cancel("Close")
            .show(ctx, |ui| {
                popup::hint(ui, "The waveforms' colours, from the lows to the highs.");
                popup::field(ui, "Low / mid / high", |ui| {
                    for c in &mut s.wave_custom {
                        ui.color_edit_button_srgb(c);
                    }
                });
            });
        if shown.answer == Some(Answer::Cancel) {
            self.open = false;
        }
    }
}
