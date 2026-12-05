//! The five stars of a track's rating: how many are lit, which star the
//! pointer is on and how they are drawn (small in the track list and
//! wherever else a rating is shown, large in the rating popup).

use eframe::egui;

use crate::theme::Theme;

/// Stars a rating shows.
pub const STARS: usize = 5;
/// Width of one star in the Rating cell, for drawing and for clicks alike.
pub const STAR_WIDTH: f32 = 13.0;
/// One star in the stored rating (0–255).
const STEP: u8 = 51;
/// Height of a small star's glyph.
const SMALL: f32 = 11.0;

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
    draw(ui.painter(), rect, lit(rating), SMALL, t);
}

/// Space the small stars take: one `STAR_WIDTH` each, a glyph high.
pub fn small_size() -> egui::Vec2 {
    egui::vec2(STAR_WIDTH * STARS as f32, SMALL)
}

/// The small stars of `rating` as a piece of a widget, drawn as the track
/// list draws them: in a select's button and options, in a tooltip.
pub fn atom<'a>(rating: u8) -> egui::Atom<'a> {
    egui::Atom::paint(small_size(), move |ui, args| {
        let t = crate::theme::get(ui.ctx());
        draw(ui.painter(), args.rect, lit(rating), SMALL, &t);
    })
}

/// The small stars of `rating` on their own, e.g. in a tooltip.
pub fn show(ui: &mut egui::Ui, rating: u8) -> egui::Response {
    egui::WidgetAtom::new(atom(rating)).show(ui).response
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
    fn the_small_stars_take_one_star_width_each() {
        let size = small_size();
        assert_eq!(star_at(size.x - 0.5, STAR_WIDTH), Some(STARS));
        assert_eq!(star_at(size.x, STAR_WIDTH), None);
    }

    /// Draws a rating select once and returns the stars on screen, top to
    /// bottom then left to right, each lit or not.
    fn select_frame(
        ctx: &egui::Context,
        value: &mut usize,
        events: Vec<egui::Event>,
    ) -> (egui::Rect, Vec<bool>) {
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(400.0, 400.0),
            )),
            events,
            ..Default::default()
        };
        let mut button = egui::Rect::NOTHING;
        let mut output = ctx.run_ui(input, |ui| {
            egui::CentralPanel::default().show(ui, |ui| {
                button = crate::select::select("stars-test", "")
                    .content(atom(rating(*value)))
                    .options(ui, value, (0..=STARS).map(|n| (n, atom(rating(n)))))
                    .rect;
            });
        });
        output.textures_delta.clear();
        let t = crate::theme::get(ctx);
        let mut stars: Vec<(egui::Pos2, bool)> = output
            .shapes
            .iter()
            .filter_map(|s| match &s.shape {
                egui::Shape::Text(text) if text.galley.text() == "★" => {
                    let colour = text.galley.job.sections.first()?.format.color;
                    assert!(colour == t.master || colour == t.text_faint);
                    Some((text.pos, colour == t.master))
                }
                _ => None,
            })
            .collect();
        stars.sort_by(|a, b| a.0.y.total_cmp(&b.0.y).then(a.0.x.total_cmp(&b.0.x)));
        (button, stars.into_iter().map(|(_, lit)| lit).collect())
    }

    fn lit_row(on: usize) -> Vec<bool> {
        (0..STARS).map(|i| i < on).collect()
    }

    #[test]
    fn a_rating_select_shows_the_list_s_stars_in_its_button_and_options() {
        let ctx = egui::Context::default();
        crate::theme::apply(&ctx);
        let mut value = 3;
        select_frame(&ctx, &mut value, Vec::new());
        let (button, closed) = select_frame(&ctx, &mut value, Vec::new());
        assert_eq!(closed, lit_row(3), "the button: three of five lit");

        let at = button.center();
        let press = |pressed| egui::Event::PointerButton {
            pos: at,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        select_frame(&ctx, &mut value, vec![egui::Event::PointerMoved(at)]);
        select_frame(&ctx, &mut value, vec![press(true)]);
        select_frame(&ctx, &mut value, vec![press(false)]);
        let (_, open) = select_frame(&ctx, &mut value, Vec::new());
        let options: Vec<bool> = (0..=STARS).flat_map(lit_row).collect();
        assert_eq!(open.len(), STARS * 7, "the button and six options");
        assert_eq!(open[..STARS], lit_row(3));
        assert_eq!(open[STARS..], options[..], "0 to 5 stars lit, in order");
    }

    #[test]
    fn beside_the_stars_is_no_star() {
        assert_eq!(star_at(-1.0, STAR_WIDTH), None);
        assert_eq!(star_at(STAR_WIDTH * 5.0, STAR_WIDTH), None);
        assert_eq!(star_at(200.0, STAR_WIDTH), None);
    }
}
