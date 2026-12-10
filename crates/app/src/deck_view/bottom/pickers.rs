//! The pad row's two pickers, as tall as its pads: the pad mode (an icon
//! button showing the mode's icon) and, in Freeze only, the slice size (a
//! short text button). A click opens the list under the button, each
//! entry with its icon when it has one, the current one marked.

use eframe::egui::{self, Rect, Response, Sense, Ui, vec2};
use fades_control::Action;
use fades_control::pad_modes::PadMode;
use fades_engine::{Command, DeckCommand, SLICE_SIZES};

use crate::i18n::tr;
use crate::toolkit::{self, Icon, palette};

use super::super::{DeckEvent, DeckView};

/// The pad mode picker's width: an icon with a little room round it.
pub(crate) const PAD_MODE_WIDTH: f32 = 30.0;
/// The slice size list's width: room for its longest size ("1/4").
pub(crate) const SLICE_SIZE_WIDTH: f32 = 36.0;
/// The square each icon of a list takes.
const LIST_ICON: f32 = 16.0;

/// A slice size as the list shows it.
fn slice_label(index: usize) -> String {
    match SLICE_SIZES.get(index) {
        Some(&b) if (b - 0.25).abs() < 1e-9 => "1/4".to_owned(),
        Some(&b) if (b - 0.5).abs() < 1e-9 => "1/2".to_owned(),
        Some(b) => format!("{b}"),
        None => String::new(),
    }
}

/// The list `button` opens: each of `items` (its icon, if any, and its
/// name), `current` marked; the one clicked.
fn list<T: PartialEq + Copy>(
    button: &Response,
    current: T,
    items: impl IntoIterator<Item = (T, Option<Icon>, String)>,
) -> Option<T> {
    let mut picked = None;
    egui::Popup::menu(button).show(|ui| {
        for (value, icon, name) in items {
            let selected = value == current;
            let clicked = ui
                .horizontal(|ui| {
                    if let Some(icon) = icon {
                        let (rect, _) =
                            ui.allocate_exact_size(vec2(LIST_ICON, LIST_ICON), Sense::hover());
                        let p = palette();
                        let ink = if selected { p.lit } else { p.text };
                        toolkit::button::paint_icon(ui.painter(), rect.center(), icon, ink);
                    }
                    crate::widgets::choice(ui, selected, name).clicked()
                })
                .inner;
            if clicked {
                picked = Some(value);
                ui.close();
            }
        }
    });
    picked
}

impl DeckView {
    /// The pad mode picker, `scale` the pad row's: what the pads (and the
    /// S4 MK2's) play. Where it was drawn.
    pub(super) fn pad_mode_picker(&mut self, ui: &mut Ui, mode: PadMode, scale: f32) -> Rect {
        let icon = crate::deck_pad_mode::icon(mode);
        let size = vec2(PAD_MODE_WIDTH * scale, self.pad_height());
        let button = ui
            .add(toolkit::Button::icon(icon).size(size))
            .on_hover_text(format!("{}: {}", tr("Pad mode"), tr(mode.name())));
        let items = crate::deck_pad_mode::options()
            .map(|(m, name)| (m, Some(crate::deck_pad_mode::icon(m)), tr(name).to_owned()));
        if let Some(chosen) = list(&button, mode, items)
            && chosen != mode
        {
            let deck = self.index;
            let mode = chosen.index();
            self.events
                .push(DeckEvent::Action(Action::PadMode { deck, mode }));
        }
        button.rect
    }

    /// The slice size list of Freeze at size `index`, `scale` the pad
    /// row's. Where it was drawn.
    pub(super) fn slice_size(
        &mut self,
        ui: &mut Ui,
        (index, scale): (usize, f32),
        out: &mut Vec<Command>,
    ) -> Rect {
        let label = slice_label(index);
        let size = vec2(SLICE_SIZE_WIDTH * scale, self.pad_height());
        let button = ui
            .add(toolkit::Button::new(&label).size(size))
            .on_hover_text(tr("Slice size in beats (an active loop is cut into eight)"));
        let items = (0..SLICE_SIZES.len()).map(|i| (i, None, slice_label(i)));
        if let Some(chosen) = list(&button, index, items)
            && chosen != index
        {
            out.push(self.deck(DeckCommand::SetSliceSize(chosen)));
        }
        button.rect
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_slice_sizes_read_as_beats() {
        let labels: Vec<String> = (0..SLICE_SIZES.len()).map(slice_label).collect();
        assert_eq!(labels, ["1/4", "1/2", "1", "2", "4", "8", "16", "32"]);
        assert_eq!(slice_label(SLICE_SIZES.len()), "");
    }
}
