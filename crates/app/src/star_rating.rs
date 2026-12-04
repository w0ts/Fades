//! The five stars of a track's rating: how many are lit, which star the
//! pointer is on and how they are drawn (small in the track list, large in
//! the rating popup).

use eframe::egui;

use crate::theme::Theme;

/// Stars a rating shows.
pub const STARS: usize = 5;
/// Width of one star in the Rating cell, for drawing and for clicks alike.
pub const STAR_WIDTH: f32 = 13.0;
/// One star in the stored rating (0–255).
const STEP: u8 = 51;

/// How many of the five stars a stored rating lights.
pub fn lit(rating: u8) -> usize {
    ((f32::from(rating) / f32::from(STEP)).round() as usize).min(STARS)
}

/// The star `x` pixels from the left edge of stars `width` wide each: 1 for
/// the first to 5 for the last. `None` beside the stars.
pub fn star_at(x: f32, width: f32) -> Option<usize> {
    (0.0..width * STARS as f32)
        .contains(&x)
        .then(|| (x / width) as usize + 1)
}

/// The stored rating of `stars` lit stars (0 clears it).
pub fn rating(stars: usize) -> u8 {
    stars.min(STARS) as u8 * STEP
}

/// Draws the stars from the left of the cell: lit ones in the rating
/// colour, the others in grey.
pub fn paint(ui: &mut egui::Ui, rating: u8, t: &Theme) {
    let size = egui::vec2(STAR_WIDTH * STARS as f32, ui.available_height());
    let (rect, _) = ui.allocate_exact_size(size, egui::Sense::hover());
    draw(ui.painter(), rect, lit(rating), 11.0, t);
}

/// Draws five stars across `rect`, the first `on` of them lit, each glyph
/// `size` points high.
pub fn draw(painter: &egui::Painter, rect: egui::Rect, on: usize, size: f32, t: &Theme) {
    let width = rect.width() / STARS as f32;
    let font = egui::FontId::proportional(size);
    for i in 0..STARS {
        let centre = egui::pos2(rect.left() + width * (i as f32 + 0.5), rect.center().y);
        let colour = if i < on { t.master } else { t.text_faint };
        painter.text(
            centre,
            egui::Align2::CENTER_CENTER,
            "★",
            font.clone(),
            colour,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ratings_light_whole_stars() {
        assert_eq!(lit(0), 0);
        assert_eq!(lit(51), 1);
        assert_eq!(lit(153), 3);
        assert_eq!(lit(255), 5);
        assert_eq!(lit(30), 1, "rounded to the nearest star");
        assert_eq!(lit(20), 0);
    }

    #[test]
    fn the_pointer_over_the_nth_star_gives_n_stars() {
        assert_eq!(star_at(1.0, STAR_WIDTH), Some(1));
        assert_eq!(star_at(STAR_WIDTH * 2.5, STAR_WIDTH), Some(3));
        assert_eq!(star_at(STAR_WIDTH * 5.0 - 0.5, STAR_WIDTH), Some(5));
        assert_eq!(star_at(26.0 * 3.5, 26.0), Some(4), "large stars");
        assert_eq!(rating(3), 153);
        assert_eq!(rating(5), 255);
        assert_eq!(rating(0), 0);
        assert_eq!(lit(rating(4)), 4);
    }

    #[test]
    fn beside_the_stars_is_no_star() {
        assert_eq!(star_at(-1.0, STAR_WIDTH), None);
        assert_eq!(star_at(STAR_WIDTH * 5.0, STAR_WIDTH), None);
        assert_eq!(star_at(200.0, STAR_WIDTH), None);
    }
}
