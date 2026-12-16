//! The colour of a cover, for the wash of the deck that plays its track
//! (`theme::Theme::deck_wash`): the hue the picture shows most, weighed by
//! how colourful its pixels are, brought to one brightness so a dark cover
//! tints as much as a light one. A picture with next to no colour gives a
//! plain grey.

use eframe::egui::{Color32, ColorImage, ecolor::HsvaGamma};

/// The hues are counted in this many parts of the circle.
const PARTS: usize = 24;
/// A pixel this far from grey (0 to 1) shows a colour.
const COLOURFUL: f32 = 0.12;
/// With fewer such pixels than this share a picture is black and white.
const COLOURLESS: f32 = 0.03;
/// How bright the colour is made, and how colourful at least and at most.
const VALUE: f32 = 0.9;
const SATURATION: (f32, f32) = (0.65, 0.95);
/// How bright the grey of a black and white picture is: the card's own, so
/// the buttons stand out from it.
const GREY: f32 = 0.12;

/// The colour `image` is known by; `None` for a picture without pixels.
pub fn of(image: &ColorImage) -> Option<Color32> {
    // Per part of the circle: the weight, and the hue's offset in the part
    // and the saturation, weighed.
    let mut parts = [(0.0_f32, 0.0_f32, 0.0_f32); PARTS];
    let (mut seen, mut colourful) = (0.0_f32, 0.0_f32);
    for pixel in image.pixels.iter().filter(|p| p.a() > 0) {
        seen += 1.0;
        let c = HsvaGamma::from(*pixel);
        let far = c.s * c.v;
        if far < COLOURFUL {
            continue;
        }
        colourful += 1.0;
        // The vivid parts say more than a large pale one.
        let weight = far * far;
        let place = c.h.rem_euclid(1.0) * PARTS as f32;
        let n = (place as usize).min(PARTS - 1);
        let (w, offset, s) = parts[n];
        parts[n] = (
            w + weight,
            offset + weight * (place - n as f32),
            s + weight * c.s,
        );
    }
    if seen == 0.0 {
        return None;
    }
    if colourful / seen < COLOURLESS {
        return Some(colour(0.0, 0.0, GREY));
    }
    // A hue on the edge of two parts counts in both: the neighbours help.
    let around = |n: usize| {
        let side = parts[(n + 1) % PARTS].0 + parts[(n + PARTS - 1) % PARTS].0;
        parts[n].0 + side / 2.0
    };
    let best = (0..PARTS).max_by(|&a, &b| around(a).total_cmp(&around(b)))?;
    let (weight, offset, saturation) = parts[best];
    if weight <= 0.0 {
        return None;
    }
    let hue = (best as f32 + offset / weight) / PARTS as f32;
    let saturation = (saturation / weight).clamp(SATURATION.0, SATURATION.1);
    Some(colour(hue, saturation, VALUE))
}

fn colour(h: f32, s: f32, v: f32) -> Color32 {
    HsvaGamma { h, s, v, a: 1.0 }.into()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn picture(parts: &[(Color32, usize)]) -> ColorImage {
        let pixels: Vec<Color32> = parts
            .iter()
            .flat_map(|&(c, n)| std::iter::repeat_n(c, n))
            .collect();
        ColorImage::new([pixels.len(), 1], pixels)
    }

    const RED: Color32 = Color32::from_rgb(200, 20, 20);
    const DARK_BLUE: Color32 = Color32::from_rgb(8, 12, 60);

    fn strongest(c: Color32) -> usize {
        let [r, g, b, _] = c.to_array();
        (0..3).max_by_key(|&i| [r, g, b][i]).unwrap()
    }

    #[test]
    fn the_colour_shown_most_wins_over_black_white_and_a_small_spot() {
        let black = (Color32::BLACK, 500);
        let white = (Color32::WHITE, 300);
        let mostly_red = picture(&[black, white, (RED, 150), (DARK_BLUE, 60)]);
        assert_eq!(strongest(of(&mostly_red).unwrap()), 0);
    }

    #[test]
    fn a_dark_cover_tints_as_much_as_a_light_one() {
        let [_, _, blue, _] = of(&picture(&[(DARK_BLUE, 100)])).unwrap().to_array();
        let [red, ..] = of(&picture(&[(RED, 100)])).unwrap().to_array();
        assert!(blue.abs_diff(red) <= 1, "{blue} and {red}");
    }

    #[test]
    fn a_black_and_white_cover_is_grey_and_none_at_all_has_no_colour() {
        let grey = of(&picture(&[(Color32::BLACK, 50), (Color32::GRAY, 50)])).unwrap();
        assert!(grey.r() == grey.g() && grey.g() == grey.b());
        assert_eq!(of(&picture(&[(Color32::TRANSPARENT, 9)])), None);
    }
}
