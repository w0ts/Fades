//! The FX page of a touch screen: the units as cards, as many across as the
//! room holds (one on a phone, two on a tablet's wide page), each with its
//! mode, its decks and its controls within a finger's reach.

use eframe::egui::{Align, Layout, Ui, vec2};
use fades_engine::{Command, DECKS, FX_UNITS, FxCommand};

use super::{FxView, mode_name};
use crate::i18n::tr;
use crate::theme;
use crate::toolkit::{Button, Space};

/// The least width a unit's card needs: its header and the knob with three
/// controls beside it.
const UNIT_MIN: f32 = 460.0;

/// How many units stand across `width`, of `units`.
pub(super) fn across(width: f32, gap: f32, units: usize) -> usize {
    (1..=units.max(1))
        .rev()
        .find(|&n| n as f32 * UNIT_MIN + (n - 1) as f32 * gap <= width)
        .unwrap_or(1)
}

/// The decks the buttons name: how many there are and their letters.
pub(crate) struct Decks<'a> {
    pub count: usize,
    pub letters: &'a [char; DECKS],
}

impl FxView {
    /// Whether FX unit `unit` takes deck `channel`'s sound.
    pub fn assigned(&self, unit: usize, channel: usize) -> bool {
        self.units
            .get(unit)
            .is_some_and(|c| c.assign.get(channel) == Some(&true))
    }

    /// Sends deck `channel` through FX unit `unit`, or takes it out.
    pub fn set_assign(&mut self, unit: usize, channel: usize, on: bool, out: &mut Vec<Command>) {
        let Some(c) = self.units.get_mut(unit) else {
            return;
        };
        if channel < DECKS && c.assign[channel] != on {
            c.assign[channel] = on;
            out.push(Command::Fx(FxCommand::Assign { channel, unit, on }));
        }
    }

    /// The page: the first `units` units (but unit 1 when `skip_first`, which
    /// something else stands in for), in rows of as many as fit.
    pub(crate) fn touch_page(
        &mut self,
        ui: &mut Ui,
        (units, skip_first): (usize, bool),
        decks: &Decks,
        out: &mut Vec<Command>,
    ) {
        let shown: Vec<usize> = (0..units.min(FX_UNITS))
            .filter(|&u| !(skip_first && u == 0))
            .collect();
        let gap = ui.spacing().item_spacing.x;
        let per_row = across(ui.available_width(), gap, shown.len());
        let width = (ui.available_width() - gap * (per_row - 1) as f32) / per_row as f32;
        for row in shown.chunks(per_row) {
            ui.horizontal_top(|ui| {
                for &u in row {
                    ui.allocate_ui_with_layout(
                        vec2(width, 0.0),
                        Layout::top_down(Align::Min),
                        |ui| {
                            let card = theme::card(&theme::get(ui.ctx()));
                            card.show(ui, |ui| {
                                ui.set_width(ui.available_width());
                                self.touch_unit(ui, u, decks, out);
                            });
                        },
                    );
                }
            });
        }
    }

    fn touch_unit(&mut self, ui: &mut Ui, u: usize, decks: &Decks, out: &mut Vec<Command>) {
        let height = crate::phone::TOUCH_TARGET / ui.ctx().zoom_factor();
        // The deck buttons stand in a square at the unit's right, over both
        // of its rows: A B beside the modes, C D beside the controls.
        let square = 2.0 * height + ui.spacing().item_spacing.x;
        ui.horizontal_top(|ui| {
            let rows = (ui.available_width() - square - Space::M).max(0.0);
            ui.vertical(|ui| {
                ui.set_width(rows);
                ui.horizontal(|ui| {
                    ui.set_min_height(height);
                    self.title(ui, u, 16.0, out);
                    ui.add_space(Space::M);
                    self.mode_buttons(ui, u, height, out);
                });
                ui.add_space(Space::S);
                ui.horizontal_top(|ui| self.compact_rest(ui, u, out));
            });
            ui.with_layout(Layout::right_to_left(Align::Min), |ui| {
                self.deck_buttons(ui, u, (height, decks), out);
            });
        });
    }

    /// Group, Single (and the drum machine while it is on), the unit's own
    /// mode lit.
    fn mode_buttons(&mut self, ui: &mut Ui, u: usize, height: f32, out: &mut Vec<Command>) {
        let current = self.units[u].mode;
        for &mode in self.mode_choices() {
            let name = tr(mode_name(mode));
            let wide = crate::toolkit::button::width(ui, name, crate::toolkit::Type::BODY)
                + 2.0 * Space::M;
            let button = Button::new(name)
                .lit(current == mode)
                .size(vec2(wide, height));
            if ui.add(button).clicked() {
                self.set_mode(u, mode, out);
            }
        }
    }

    /// One button per deck, lit while the deck goes through the unit: in a
    /// square, two by two in the letters' order (A B over C D).
    fn deck_buttons(
        &mut self,
        ui: &mut Ui,
        u: usize,
        (height, decks): (f32, &Decks),
        out: &mut Vec<Command>,
    ) {
        let count = decks.count.min(DECKS);
        let mut order: Vec<usize> = (0..count).collect();
        order.sort_by_key(|&d| decks.letters[d]);
        ui.vertical(|ui| {
            for row in square_rows(&order) {
                ui.horizontal(|ui| {
                    for &d in row {
                        let letter = decks.letters[d].to_string();
                        let button = Button::new(&letter)
                            .lit(self.assigned(u, d))
                            .size(vec2(height, height));
                        let hint = format!("{} {}", tr("FX on deck"), letter);
                        if ui.add(button).on_hover_text(hint).clicked() {
                            let on = !self.assigned(u, d);
                            self.set_assign(u, d, on, out);
                        }
                    }
                });
            }
        });
    }
}

/// The deck buttons' rows: two a row, so four decks make a square.
fn square_rows(order: &[usize]) -> std::slice::Chunks<'_, usize> {
    order.chunks(2)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_deck_buttons_make_a_square_of_two_rows() {
        let rows: Vec<&[usize]> = square_rows(&[0, 1, 2, 3]).collect();
        assert_eq!(rows, vec![&[0, 1][..], &[2, 3][..]], "A B over C D");
        let rows: Vec<&[usize]> = square_rows(&[0, 1]).collect();
        assert_eq!(rows, vec![&[0, 1][..]], "two decks: one row");
    }

    #[test]
    fn units_stand_across_as_far_as_the_room_holds_them() {
        let gap = 8.0;
        assert_eq!(across(390.0, gap, 4), 1, "a phone");
        assert_eq!(across(800.0, gap, 4), 1, "a tablet upright");
        assert_eq!(across(1000.0, gap, 4), 2, "a tablet across");
        assert_eq!(across(1000.0, gap, 1), 1, "one unit");
        assert_eq!(across(2000.0, gap, 2), 2, "never more than there are");
        assert_eq!(across(0.0, gap, 0), 1);
    }

    #[test]
    fn a_decks_button_sends_it_through_the_unit_once_and_takes_it_out() {
        let mut view = FxView::new(48_000, crate::kits::KitLibrary::none());
        let mut out = Vec::new();
        assert!(!view.assigned(0, 2));
        view.set_assign(0, 2, true, &mut out);
        view.set_assign(0, 2, true, &mut out);
        assert!(view.assigned(0, 2));
        assert_eq!(out.len(), 1, "said once");
        view.set_assign(0, 2, false, &mut out);
        assert!(!view.assigned(0, 2));
        assert_eq!(out.len(), 2);
        view.set_assign(FX_UNITS, 0, true, &mut out);
        view.set_assign(0, DECKS, true, &mut out);
        assert_eq!(out.len(), 2, "outside the units and decks nothing happens");
    }
}
