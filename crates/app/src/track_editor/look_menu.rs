//! The Track Editor's own right-click panel on its waveform and stem lanes:
//! the waveform's mode, as the decks' panel offers it, kept for the editor
//! alone (`Settings::track_editor_wave`). One button per mode; a click
//! picks and closes. The editor's palette is not offered: it keeps the one
//! stored (Tricolor unless another was).

use eframe::egui::{self, Popup, PopupCloseBehavior, Response, Ui};

use crate::deck_view::layout_menu::{ROW_GAP, wave_mode_group, wave_mode_width};
use crate::waveform::{WaveLook, WaveMode};

use super::Act;

/// `look` with the mode `mode`, its palette kept.
pub fn picked(look: WaveLook, mode: WaveMode) -> WaveLook {
    WaveLook { mode, ..look }
}

/// The panel on a right-click of `response`: the editor's `look` shown,
/// a choice asked for as [`Act::Look`]. Returns the panel's rectangle
/// while it is open.
pub(super) fn look_popup(
    response: &Response,
    look: WaveLook,
    acts: &mut Vec<Act>,
) -> Option<egui::Rect> {
    let popup =
        Popup::context_menu(response).close_behavior(PopupCloseBehavior::CloseOnClickOutside);
    let shown = popup.show(|ui| panel(ui, look.mode))?;
    if let Some(mode) = shown.inner {
        acts.push(Act::Look(picked(look, mode)));
    }
    Some(shown.response.rect)
}

/// The waveform modes' column, as tall as its buttons.
fn panel(ui: &mut Ui, current: WaveMode) -> Option<WaveMode> {
    let choice = ui
        .vertical(|ui| {
            ui.spacing_mut().item_spacing.y = ROW_GAP;
            let width = wave_mode_width(ui);
            ui.set_width(width);
            wave_mode_group(ui, current, width)
        })
        .inner;
    if choice.is_some() {
        ui.close();
    }
    choice
}

#[cfg(test)]
mod tests {
    use crate::waveform::WavePalette;

    use super::*;

    #[test]
    fn a_choice_changes_the_mode_and_keeps_the_palette() {
        let look = WaveLook {
            mode: WaveMode::Mono,
            palette: WavePalette::Fire,
        };
        assert_eq!(
            picked(look, WaveMode::Spectrum),
            WaveLook {
                mode: WaveMode::Spectrum,
                palette: WavePalette::Fire,
            }
        );
    }

    /// A frame of a 1400 x 900 window with a waveform at the bottom, the
    /// panel's remembered size first made as tall as the window when
    /// `inflate`: the panel's rectangle if it is open.
    fn frame(ctx: &egui::Context, events: Vec<egui::Event>, inflate: bool) -> Option<egui::Rect> {
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(1400.0, 900.0),
            )),
            events,
            ..egui::RawInput::default()
        };
        let mut rect = None;
        let mut output = ctx.run_ui(input, |ui| {
            ui.add_space(500.0);
            let size = egui::vec2(1300.0, 300.0);
            let (_, response) = ui.allocate_exact_size(size, egui::Sense::click_and_drag());
            let id = Popup::default_response_id(&response);
            if inflate && let Some(mut state) = egui::AreaState::load(ui.ctx(), id) {
                state.size = state.size.map(|s| egui::vec2(s.x, 900.0));
                let layer = egui::LayerId::new(egui::Order::Foreground, id);
                ui.ctx()
                    .memory_mut(|m| m.areas_mut().set_state(layer, state));
            }
            rect = look_popup(&response, WaveLook::default(), &mut Vec::new());
        });
        output.textures_delta.clear();
        rect
    }

    #[test]
    fn the_panel_opens_at_the_pointer_with_the_modes_only() {
        let ctx = egui::Context::default();
        ctx.set_pixels_per_point(2.0);
        crate::theme::apply(&ctx);
        let at = egui::pos2(700.0, 650.0);
        let press = |pressed| egui::Event::PointerButton {
            pos: at,
            button: egui::PointerButton::Secondary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        frame(&ctx, vec![egui::Event::PointerMoved(at)], false);
        frame(&ctx, vec![press(true)], false);
        frame(&ctx, vec![press(false)], false);
        let rect = frame(&ctx, Vec::new(), false).expect("opens");
        let rect = frame(&ctx, Vec::new(), false).unwrap_or(rect);
        // A caption and six buttons, one column: no palettes.
        assert!(rect.height() > 120.0 && rect.height() < 200.0, "{rect:?}");
        assert!(rect.width() < 200.0, "one column: {rect:?}");
        assert!(
            rect.x_range().contains(at.x) || (rect.left() - at.x).abs() < 30.0,
            "at the pointer: {rect:?}"
        );
        assert!(
            (rect.top() - at.y).abs() < 30.0 || (rect.bottom() - at.y).abs() < 30.0,
            "at the pointer: {rect:?}"
        );
        frame(&ctx, Vec::new(), true);
        let after = frame(&ctx, Vec::new(), false).expect("still open");
        let after = frame(&ctx, Vec::new(), false).unwrap_or(after);
        assert!(
            after.height() < 200.0,
            "a size too tall does not stick: {after:?}"
        );
    }
}
