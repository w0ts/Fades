//! The small popup a click on a track's stars opens: it names what is being
//! rated, shows five large stars with a preview under the pointer, and sets
//! the rating only when a star (or "No rating") is picked. Escape or a click
//! outside closes it and changes nothing.

use eframe::egui::{self, RichText, Ui};

use super::Browser;
use super::table::{Pending, clicked_outside};
use crate::i18n::tr;
use crate::star_rating::{self, STARS};
use crate::theme;

/// Width of one star in the popup.
const BIG_STAR: f32 = 26.0;

#[derive(Debug, Clone, PartialEq)]
pub(super) struct RatingPopup {
    /// The tracks a pick rates.
    pub tracks: Vec<i64>,
    /// What the popup names: the track, or how many tracks.
    pub title: String,
    /// The rating shown when the pointer is not on a star.
    pub rating: u8,
    /// Top left corner: under the clicked cell.
    pub at: egui::Pos2,
    /// The frame that opened it (its own click is not a click outside).
    pub opened: u64,
}

/// The tracks a rating picked for `clicked` applies to: the whole selection
/// when `clicked` is part of a selection of several, otherwise that track
/// alone.
pub(super) fn targets(clicked: i64, selected: &[i64]) -> Vec<i64> {
    if selected.len() > 1 && selected.contains(&clicked) {
        selected.to_vec()
    } else {
        vec![clicked]
    }
}

impl Browser {
    /// Opens the popup for the stars of `row`, under the point `at`.
    pub(super) fn open_rating(&mut self, row: usize, at: egui::Pos2) {
        let Some((&id, track)) = self.view.get(row).and_then(|id| Some((id, self.row(*id)?)))
        else {
            return;
        };
        if self.read_only(id) {
            return;
        }
        let rating = track.rating;
        let name = if track.artist.is_empty() {
            track.title.clone()
        } else {
            format!("{} - {}", track.artist, track.title)
        };
        let selected: Vec<i64> = self.selected_rows().into_iter().map(|(_, id)| id).collect();
        let tracks = targets(id, &selected);
        let title = if tracks.len() > 1 {
            format!("{} {}", tracks.len(), tr("tracks"))
        } else {
            name
        };
        let opened = self
            .ctx
            .as_ref()
            .map_or(0, egui::Context::cumulative_frame_nr);
        self.rating_popup = Some(RatingPopup {
            tracks,
            title,
            rating,
            at,
            opened,
        });
    }

    pub(super) fn show_rating_popup(&mut self, ctx: &egui::Context) {
        let Some(popup) = &self.rating_popup else {
            return;
        };
        let mut pick = None;
        let area = egui::Area::new(egui::Id::unique("browser-rating-popup"))
            .order(egui::Order::Foreground)
            .fixed_pos(popup.at)
            .constrain(true)
            .show(ctx, |ui| {
                egui::Frame::menu(ui.style()).show(ui, |ui| pick = rating_body(ui, popup));
            });
        crate::escape::menu_shown(ctx);
        if let Some(rating) = pick {
            let tracks = popup.tracks.clone();
            self.rating_popup = None;
            self.apply(Pending::RateTrack(tracks, rating));
        } else if clicked_outside(ctx, area.response.rect, popup.opened)
            || ctx.input(|i| i.key_pressed(egui::Key::Escape))
        {
            self.rating_popup = None;
        }
    }
}

/// The popup's content; the rating picked, if any.
fn rating_body(ui: &mut Ui, popup: &RatingPopup) -> Option<u8> {
    let t = theme::get(ui.ctx());
    let size = egui::vec2(BIG_STAR * STARS as f32, BIG_STAR);
    ui.set_max_width(size.x.max(240.0));
    ui.add(egui::Label::new(RichText::new(&popup.title).color(t.text)).truncate());
    let (rect, stars) = ui.allocate_exact_size(size, egui::Sense::click());
    let hovered = stars
        .hover_pos()
        .and_then(|p| star_rating::star_at(p.x - rect.left(), BIG_STAR));
    if hovered.is_some() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    let on = hovered.unwrap_or_else(|| star_rating::lit(popup.rating));
    star_rating::draw(ui.painter(), rect, on, 22.0, &t);
    let mut pick = stars
        .clicked()
        .then(|| stars.interact_pointer_pos())
        .flatten()
        .and_then(|p| star_rating::star_at(p.x - rect.left(), BIG_STAR))
        .map(star_rating::rating);
    if ui.button(tr("No rating")).clicked() {
        pick = Some(0);
    }
    pick
}

#[cfg(test)]
mod tests {
    use super::targets;

    #[test]
    fn a_pick_rates_the_selection_only_when_the_clicked_track_is_in_it() {
        assert_eq!(targets(2, &[1, 2, 3]), [1, 2, 3]);
        assert_eq!(targets(5, &[1, 2, 3]), [5], "clicked outside the selection");
        assert_eq!(targets(2, &[2]), [2]);
        assert_eq!(targets(2, &[]), [2]);
    }
}
