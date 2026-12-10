//! The bar over the matched list: which deck to match, what it is matched
//! on, and one card per dimension with its target and weight.

use crate::toolkit::Type;
use std::collections::HashMap;

use eframe::egui::{self, Color32, Sense, Ui, pos2, vec2};
use fades_library::TrackRow;
use fades_library::matching::{DIMS, Dim, Group, Kind};

use super::settings::KeyMode;
use super::{Matching, title};
use crate::browser::auto_button::AutoButton;
use crate::i18n::tr;
use crate::theme::{self, Theme};
use crate::widgets;

/// The room between two columns of the cards panel, its line in the middle.
const COLUMN_GAP: f32 = 12.0;

/// A card at its narrowest; cards stretch to fill their line.
const CARD_MIN_W: f32 = 130.0;
/// Between cards.
const GAP: f32 = 6.0;
/// Each of the three lines of a card: name, target, weight.
const ROW_H: f32 = 16.0;
const ROW_GAP: f32 = 2.0;
const PAD_TOP: f32 = 4.0;
const PAD_BOTTOM: f32 = 5.0;
const PAD_X: f32 = 8.0;
const CARD_H: f32 = PAD_TOP + 3.0 * ROW_H + 2.0 * ROW_GAP + PAD_BOTTOM;
/// The deck picker and AUTO, left of the cards.
const DECKS_W: f32 = 120.0;
/// The ⟲ button.
const SYNC_W: f32 = 20.0;

/// A colour from hue (degrees), saturation and lightness (0..1).
pub fn hsl(hue: u16, saturation: f32, lightness: f32, alpha: f32) -> Color32 {
    let sector = f32::from(hue % 360) / 60.0;
    let chroma = (1.0 - (2.0 * lightness - 1.0).abs()) * saturation;
    let second = chroma * (1.0 - (sector % 2.0 - 1.0).abs());
    let (red, green, blue) = match sector as u8 {
        0 => (chroma, second, 0.0),
        1 => (second, chroma, 0.0),
        2 => (0.0, chroma, second),
        3 => (0.0, second, chroma),
        4 => (second, 0.0, chroma),
        _ => (chroma, 0.0, second),
    };
    let lift = lightness - chroma / 2.0;
    let byte = |v: f32| ((v + lift) * 255.0).round() as u8;
    Color32::from_rgba_unmultiplied(byte(red), byte(green), byte(blue), byte_of(alpha))
}

fn byte_of(unit: f32) -> u8 {
    (unit * 255.0).round() as u8
}

impl Matching {
    /// The bar: decks, AUTO, readout and buttons, then the cards.
    pub fn bar(
        &mut self,
        ui: &mut Ui,
        rows: &[TrackRow],
        index: &HashMap<i64, usize>,
        auto: &mut AutoButton,
    ) {
        let t = theme::get(ui.ctx());
        let readout = self.readout(rows, index);
        ui.horizontal_top(|ui| {
            let column = egui::Layout::top_down(egui::Align::Min);
            ui.allocate_ui_with_layout(vec2(DECKS_W, CARD_H), column, |ui| {
                ui.set_width(DECKS_W);
                ui.spacing_mut().item_spacing.y = 2.0;
                self.decks(ui, auto, &readout);
                self.stats_button(ui);
            });
            ui.add_space(GAP);
            let cards = ui.available_width().max(CARD_MIN_W);
            ui.allocate_ui_with_layout(vec2(cards, CARD_H), column, |ui| {
                ui.set_width(cards);
                // A right-click on the cards chooses which ones show.
                let shown = ui
                    .scope_builder(egui::UiBuilder::new().sense(egui::Sense::click()), |ui| {
                        ui.style_mut().interaction.selectable_labels = false;
                        self.cards_row(ui, &t);
                    })
                    .response;
                self.cards_menu(&shown);
            });
        });
    }

    /// Left of the cards: the deck to match and AUTO. What is matched
    /// shows on the deck buttons' hint.
    fn decks(&mut self, ui: &mut Ui, auto: &mut AutoButton, readout: &str) {
        // One joined control: the letters side by side, only the chosen lit.
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 0.0;
            let count = self.deck_count.max(1);
            let size = vec2(DECKS_W / count as f32, 20.0);
            let hint = format!(
                "{readout}\n\n{}",
                tr("Match the track on this deck; click again to match none")
            );
            for d in 0..self.deck_count {
                let letter = fades_control::deck_letter(d).to_string();
                let button = crate::toolkit::Button::new(&letter)
                    .lit(self.deck == Some(d))
                    .size(size);
                if ui.add(button).on_hover_text(hint.trim_start()).clicked() {
                    self.pick(d);
                }
            }
        });
        auto.ui(ui);
    }

    /// Under the deck buttons: Stats.
    fn stats_button(&mut self, ui: &mut Ui) {
        let size = vec2(DECKS_W, 20.0);
        let stats = crate::toolkit::Button::new(tr("Stats"))
            .lit(self.stats.open)
            .size(size);
        if ui
            .add(stats)
            .on_hover_text(tr("How the collection spreads on each dimension"))
            .clicked()
        {
            self.toggle_stats();
        }
    }

    /// The Stats button: shows the Stats page in the browser pane, or the
    /// matches again.
    pub(crate) fn toggle_stats(&mut self) {
        self.stats.open = !self.stats.open;
    }

    /// The cards, on as few lines as fit them at their narrowest, shared out
    /// evenly between the lines and stretched to fill each line.
    fn cards_row(&mut self, ui: &mut Ui, t: &Theme) {
        let shown: Vec<&'static Dim> = DIMS
            .iter()
            .filter(|d| self.settings.card(d.key).shown)
            .collect();
        if shown.is_empty() {
            return;
        }
        let full = ui.available_width();
        let per_line = (((full + GAP) / (CARD_MIN_W + GAP)).floor() as usize).clamp(1, shown.len());
        let mut rest = shown.as_slice();
        for count in line_lengths(shown.len(), per_line) {
            let (line, after) = rest.split_at(count);
            rest = after;
            let width = (full - GAP * (count - 1) as f32) / count as f32;
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = GAP;
                for dim in line {
                    self.card(ui, dim, width, t);
                }
            });
            ui.add_space(GAP - ui.spacing().item_spacing.y);
        }
    }

    fn readout(&self, rows: &[TrackRow], index: &HashMap<i64, usize>) -> String {
        let Some(shown) = self.shown() else {
            return String::new();
        };
        match shown.source {
            Some((id, tempo, _)) => {
                let name = index
                    .get(&id)
                    .map_or_else(String::new, |&i| title(&rows[i]));
                let tempo = tempo.map_or_else(String::new, |b| format!("  {b:.1} BPM"));
                format!("{} {name}{tempo}", tr("After:"))
            }
            None if self.deck.is_some() => {
                tr("The deck has no track from the collection.").to_owned()
            }
            None => format!(
                "{} {}",
                shown.list.len(),
                tr("tracks at random; pick a deck to match its track.")
            ),
        }
    }

    /// The source track's value of `dim` on 0..1.
    fn source_value(&self, dim: &Dim) -> Option<f64> {
        let data = self.data.as_ref()?;
        let (id, _, _) = self.shown()?.source?;
        let i = data.pool.ids.iter().position(|x| *x == id)?;
        data.pool.value(dim, i)
    }

    /// One card: its name (a click turns it on or off; Key's cycles the key
    /// mode) and ⟲ on one line, the target under it, the weight under that.
    /// The card fills up to the playing track's value.
    fn card(&mut self, ui: &mut Ui, dim: &'static Dim, width: f32, t: &Theme) {
        let card = self.settings.card(dim.key);
        let key_off = dim.kind == Kind::Key && self.settings.key_mode == KeyMode::Off;
        let on = card.counts() && !key_off;
        let source = self.source_value(dim);
        let (rect, _) = ui.allocate_exact_size(vec2(width, CARD_H), Sense::hover());
        let painter = ui.painter_at(rect);
        painter.rect_filled(rect, 0.0, t.surface);
        if let Some(v) = source.filter(|_| on) {
            let fill = egui::Rect::from_min_size(rect.min, vec2(width * v as f32, CARD_H));
            painter.rect_filled(fill, 0.0, hsl(dim.hue, 0.55, 0.34, 0.38));
        }
        painter.rect_stroke(rect, 0.0, (1.0, t.border), egui::StrokeKind::Inside);
        let inner = rect.shrink2(vec2(PAD_X, 0.0));
        let line = |row: usize| {
            egui::Rect::from_min_size(
                pos2(
                    inner.left(),
                    rect.top() + PAD_TOP + (ROW_H + ROW_GAP) * row as f32,
                ),
                vec2(inner.width(), ROW_H),
            )
        };
        let scalar = dim.kind == Kind::Scalar;
        let head = line(0);
        let title_w = head.width() - if scalar { SYNC_W + 4.0 } else { 0.0 };
        let title_at = egui::Rect::from_min_size(head.min, vec2(title_w, ROW_H));
        let name = match dim.kind {
            Kind::Key => self.settings.key_mode.name(),
            _ => dim.name(),
        };
        let ink = if on { t.text } else { t.text_faint };
        let galley = fitted_title(&painter, name, title_w, ink);
        let y = head.center().y - galley.size().y / 2.0;
        painter.galley(pos2(head.left(), y), galley, ink);
        let header = ui
            .interact(
                title_at,
                ui.scope_id().with(("card", dim.key)),
                Sense::click(),
            )
            .on_hover_text(about(dim));
        if header.clicked() {
            if dim.kind == Kind::Key {
                self.settings.key_mode = self.settings.key_mode.next();
            } else {
                let c = self.settings.card_mut(dim.key);
                if c.active && c.strength > 0 {
                    c.active = false;
                } else {
                    c.turn_on(dim);
                }
            }
        }
        if scalar {
            let sync_at = egui::Rect::from_min_size(
                pos2(head.right() - SYNC_W, head.top()),
                vec2(SYNC_W, ROW_H),
            );
            let tip = if card.sync {
                tr("Follows the playing track's value; click to hold it")
            } else {
                tr("Held; click to follow the playing track's value")
            };
            let r = ui
                .interact(
                    sync_at,
                    ui.scope_id().with(("sync", dim.key)),
                    Sense::click(),
                )
                .on_hover_text(tip);
            let colour = match (on, card.sync) {
                (false, _) => t.text_faint,
                (true, true) => t.cue,
                (true, false) => t.text_dim,
            };
            painter.text(
                sync_at.center(),
                egui::Align2::CENTER_CENTER,
                crate::theme::RESET,
                egui::FontId::proportional(Type::BODY),
                colour,
            );
            if r.clicked() {
                self.settings.card_mut(dim.key).set_sync(!card.sync, dim);
            }
            self.target(ui, dim, line(1), source, on);
        }
        self.weight(ui, dim, line(2), on, t);
    }

    /// The target: a thin line up to it and a tall tick on it.
    fn target(
        &mut self,
        ui: &mut Ui,
        dim: &'static Dim,
        row: egui::Rect,
        source: Option<f64>,
        on: bool,
    ) {
        let card = self.settings.card(dim.key);
        let t = theme::get(ui.ctx());
        let target = if card.sync {
            source
        } else {
            Some(f64::from(card.value) / 100.0)
        };
        let colour = if on {
            hsl(dim.hue, 0.45, 0.6, 1.0)
        } else {
            t.text_faint
        };
        let painter = ui.painter_at(row.expand(1.0));
        if let Some(v) = target {
            let x = row.left() + row.width() * v as f32;
            let groove = egui::Rect::from_min_max(
                pos2(row.left(), row.center().y - 1.5),
                pos2(x, row.center().y + 1.5),
            );
            painter.rect_filled(groove, 0.0, colour);
            let tick = egui::Rect::from_center_size(pos2(x, row.center().y), vec2(3.0, 15.0));
            painter.rect_filled(tick, 0.0, colour);
        }
        let readout = target.map_or_else(|| "—".to_owned(), |v| format!("{:.0}", v * 100.0));
        let r = ui
            .interact(
                row,
                ui.scope_id().with(("value", dim.key)),
                Sense::click_and_drag(),
            )
            .on_hover_text(format!(
                "{}: {} ← {} → {}",
                tr("Target"),
                dim.poles.0,
                readout,
                dim.poles.1
            ));
        if let Some(p) = r
            .interact_pointer_pos()
            .filter(|_| r.clicked() || r.dragged())
        {
            let value = (((p.x - row.left()) / row.width()).clamp(0.0, 1.0) * 100.0).round() as u8;
            self.settings.card_mut(dim.key).set_value(value, dim);
        }
    }

    /// The weight: an 8 px groove filled in the card's colour (as strong as
    /// the weight), with a light handle.
    fn weight(&mut self, ui: &mut Ui, dim: &'static Dim, row: egui::Rect, on: bool, t: &Theme) {
        let card = self.settings.card(dim.key);
        let painter = ui.painter_at(row.expand(2.0));
        let groove = egui::Rect::from_center_size(row.center(), vec2(row.width(), 8.0));
        painter.rect_filled(groove, 0.0, t.control);
        let saturation = if on {
            f32::from(card.strength) / 100.0
        } else {
            0.0
        };
        let accent = hsl(dim.hue, saturation, 0.58, 1.0);
        let x = groove.left() + groove.width() * f32::from(card.strength) / 100.0;
        painter.rect_filled(
            egui::Rect::from_min_max(groove.min, pos2(x, groove.bottom())),
            0.0,
            accent,
        );
        let handle = egui::Rect::from_center_size(
            pos2(
                x.clamp(groove.left() + 5.0, groove.right() - 5.0),
                groove.center().y,
            ),
            vec2(10.0, 14.0),
        );
        painter.rect_filled(handle, 0.0, t.text);
        painter.rect_stroke(handle, 0.0, (2.0, accent), egui::StrokeKind::Inside);
        let r = ui
            .interact(
                row,
                ui.scope_id().with(("weight", dim.key)),
                Sense::click_and_drag(),
            )
            .on_hover_text(format!("{} {}", tr("Weight:"), card.strength));
        if let Some(p) = r
            .interact_pointer_pos()
            .filter(|_| r.clicked() || r.dragged())
        {
            let strength =
                (((p.x - groove.left()) / groove.width()).clamp(0.0, 1.0) * 100.0).round() as u8;
            let c = self.settings.card_mut(dim.key);
            c.strength = strength;
            c.active = strength > 0;
        }
    }

    /// Which dimensions have a card: one panel, a column per group, open
    /// while the switches are clicked.
    fn cards_menu(&mut self, cards: &egui::Response) {
        crate::widgets::panel_menu(cards, |ui| {
            // The lines between the columns are drawn as tall as the
            // columns: a separator would take the whole height a menu may
            // have, the screen's.
            ui.horizontal_top(|ui| {
                let top = ui.cursor().top();
                let mut bottom = top;
                let mut gaps = Vec::new();
                for (n, group) in Group::ALL.into_iter().enumerate() {
                    if n > 0 {
                        gaps.push(ui.cursor().left() + COLUMN_GAP / 2.0);
                        ui.add_space(COLUMN_GAP);
                    }
                    let column = ui.vertical(|ui| self.cards_group(ui, group)).response;
                    bottom = bottom.max(column.rect.bottom());
                }
                let stroke = ui.visuals().widgets.noninteractive.bg_stroke;
                for x in gaps {
                    ui.painter().vline(x, top..=bottom, stroke);
                }
            });
            ui.separator();
            if ui.button(tr("Back to the ★ cards")).clicked() {
                self.settings.cards.clear();
            }
        });
    }

    /// One group's column of the cards panel: its caption and a switch per
    /// dimension.
    fn cards_group(&mut self, ui: &mut Ui, group: Group) {
        crate::toolkit::text::caption(ui, &tr(group.title()).to_uppercase());
        for dim in DIMS.iter().filter(|d| d.group == group) {
            let mut shown = self.settings.card(dim.key).shown;
            let label = if dim.starred() {
                format!("{} ★", dim.label)
            } else {
                dim.label.to_owned()
            };
            let r = ui.add_enabled(!dim.locked(), egui::Checkbox::new(&mut shown, label));
            if r.on_hover_text(dim.about).changed() {
                self.settings.card_mut(dim.key).shown = shown;
            }
        }
    }
}

/// A card's title in its width: spaced out when it fits, else tighter, then
/// smaller; cut only when even the smallest does not fit.
/// How many cards each line holds when a line takes `most` at the narrowest:
/// the fewest lines, their lengths no more than one card apart, the longer
/// ones first.
fn line_lengths(count: usize, most: usize) -> Vec<usize> {
    let lines = count.div_ceil(most.max(1));
    (0..lines)
        .map(|line| count / lines + usize::from(line < count % lines))
        .collect()
}

fn fitted_title(
    painter: &egui::Painter,
    name: &str,
    width: f32,
    ink: Color32,
) -> std::sync::Arc<egui::Galley> {
    const TRIES: [(f32, f32); 4] = [
        (10.5, widgets::LABEL_TRACKING),
        (10.5, 0.0),
        (9.5, 0.0),
        (8.5, 0.0),
    ];
    for (size, tracking) in TRIES {
        let galley = painter.layout_job(widgets::hud_job(name, size, tracking, ink));
        if galley.size().x <= width {
            return galley;
        }
    }
    let (size, tracking) = TRIES[TRIES.len() - 1];
    let mut job = widgets::hud_job(name, size, tracking, ink);
    job.wrap = egui::text::TextWrapping::truncate_at_width(width);
    painter.layout_job(job)
}

fn about(dim: &Dim) -> String {
    format!(
        "{}\n\n{}\n{} ↔ {}",
        dim.label, dim.about, dim.poles.0, dim.poles.1
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cards_are_shared_out_evenly_between_the_fewest_lines() {
        assert_eq!(line_lengths(10, 10), [10]);
        assert_eq!(line_lengths(10, 8), [5, 5], "not eight and two");
        assert_eq!(line_lengths(11, 8), [6, 5]);
        assert_eq!(line_lengths(10, 3), [3, 3, 2, 2]);
        assert_eq!(line_lengths(3, 0), [1, 1, 1]);
    }

    #[test]
    fn hues_turn_into_colours() {
        assert_eq!(hsl(0, 1.0, 0.5, 1.0), Color32::from_rgb(255, 0, 0));
        assert_eq!(hsl(120, 1.0, 0.5, 1.0), Color32::from_rgb(0, 255, 0));
        assert_eq!(hsl(240, 1.0, 0.5, 1.0), Color32::from_rgb(0, 0, 255));
    }
}
