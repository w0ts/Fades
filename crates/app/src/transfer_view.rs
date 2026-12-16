//! The one view of a [`TransferList`]: "12 of 340 tracks" with a bar, then a
//! row per file in a scroll area short enough for a phone: a mark (✓
//! arrived, ✗ failed, … still to come) and the track's name; a failed one
//! says why on a line under it (a touch screen has no pointer to hover). Every transfer path shows its list with it.

use eframe::egui::{self, Label, Ui, vec2};

use crate::i18n::tr;
use crate::toolkit::ink::{Ink, rich};
use crate::toolkit::text;
use crate::toolkit::{Space, Type, Width};
use crate::transfer_list::{Entry, State, TransferList};

/// The height of the rows' scroll area: about seven rows, so the list and
/// what is around it fit a phone held sideways.
const LIST_HEIGHT: f32 = 120.0;
/// The bar's thickness.
const BAR_HEIGHT: f32 = Space::S;

/// The mark of a file's state, and its ink.
fn mark(state: &State) -> (&'static str, Ink) {
    match state {
        State::Arrived => ("✓", Ink::Good),
        State::Failed(_) => ("✗", Ink::Danger),
        State::Waiting => ("…", Ink::Faint),
    }
}

/// "12 of 340 tracks", with ", 2 failed" when some did not come. `what`
/// is already translated.
pub fn header(list: &TransferList, what: &str) -> String {
    let line = format!("{} {} {} {what}", list.arrived(), tr("of"), list.total());
    if list.failed() == 0 {
        return line;
    }
    format!("{line}, {} {}", list.failed(), tr("failed"))
}

/// Draws `list` (see the module); `id` tells its scroll area apart, `what`
/// names the files ("tracks", "files"), already translated.
pub fn show(ui: &mut Ui, id: &str, list: &TransferList, what: &str) {
    ui.label(rich(header(list, what), Ink::Text).strong());
    let width = ui.available_width().min(Width::LONG);
    text::share_bar(
        ui,
        vec2(width, BAR_HEIGHT),
        list.fraction(),
        crate::toolkit::palette().lit,
    );
    egui::ScrollArea::vertical()
        .id_salt(("transfer-list", id))
        .max_height(LIST_HEIGHT)
        .auto_shrink([false, true])
        .show(ui, |ui| {
            for entry in list.rows() {
                row(ui, entry);
            }
            if list.waiting_more() > 0 {
                text::hint(
                    ui,
                    format!("+ {} {}", list.waiting_more(), tr("more to come")),
                );
            }
        });
}

/// One file: its mark and its name, cut to the width; a failed one says
/// why on the line under it.
fn row(ui: &mut Ui, entry: &Entry) {
    let (sign, ink) = mark(&entry.state);
    let name_ink = match entry.state {
        State::Waiting => Ink::Dim,
        _ => Ink::Text,
    };
    ui.horizontal(|ui| {
        ui.label(rich(sign, ink).size(Type::SMALL));
        ui.add(Label::new(rich(entry.name.as_str(), name_ink).size(Type::SMALL)).truncate());
    });
    if let State::Failed(reason) = &entry.state
        && !reason.is_empty()
    {
        ui.add(Label::new(rich(reason.as_str(), Ink::Dim).size(Type::SMALL)).truncate())
            .on_hover_text(reason.as_str());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_header_counts_and_names_the_failures() {
        let mut list = TransferList::new(340);
        list.set_counts(12, 340);
        assert_eq!(header(&list, "tracks"), "12 of 340 tracks");
        list.fail("a", "A", "gone");
        assert_eq!(header(&list, "tracks"), "12 of 340 tracks, 1 failed");
    }

    /// The marks are drawn by the fonts the app bundles (a touch device
    /// has no system font to fall back on).
    #[test]
    fn the_marks_are_in_the_bundled_fonts() {
        use ab_glyph::Font as _;
        let defs = crate::theme::fonts();
        let fonts: Vec<ab_glyph::FontRef<'_>> = defs
            .font_data
            .values()
            .filter_map(|d| ab_glyph::FontRef::try_from_slice(d.bytes()).ok())
            .collect();
        for state in [State::Arrived, State::Failed(String::new()), State::Waiting] {
            let sign = mark(&state).0.chars().next().unwrap();
            assert!(
                fonts.iter().any(|f| f.glyph_id(sign).0 != 0),
                "{sign} has no glyph"
            );
        }
    }
}
