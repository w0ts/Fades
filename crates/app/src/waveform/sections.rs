//! How a track's sections paint over and under its waveforms: a line and a
//! named tag where each starts, the bar numbers within a section, the strip
//! of coloured blocks under the overview and the waveform tinted in a
//! section's colour. Which sections, where and in what colour is decided
//! in `crate::track_sections`; this only paints.

use eframe::egui::{self, Color32, Rect, Stroke, pos2, vec2};

use super::{WaveMode, WaveStyle, x_of};
use crate::toolkit::{self, Space, Type};

/// The height of the strip of section blocks under an overview.
pub const STRIP: f32 = Type::MICRO + 2.0 * Space::XS;
/// The narrowest gap between two bar lines that still shows their numbers.
const NUMBER_ROOM: f32 = 14.0;

fn tint_id() -> egui::Id {
    egui::Id::unique("fades-section-tint")
}

/// Whether the big waveforms take their section's colour (Preferences).
pub fn set_section_tint(ctx: &egui::Context, on: bool) {
    ctx.data_mut(|d| d.insert_temp(tint_id(), on));
}

pub fn section_tint(ctx: &egui::Context) -> bool {
    ctx.data(|d| d.get_temp(tint_id())).unwrap_or(false)
}

/// `style` drawn in one colour: a section's.
#[must_use]
pub fn tinted(style: &WaveStyle, colour: Color32) -> WaveStyle {
    WaveStyle {
        mode: WaveMode::Mono,
        colors: [colour; 3],
        ..*style
    }
}

/// The part of `rect` between the times `from` and `to` of `window`.
pub fn span_rect(rect: Rect, window: (f64, f64), (from, to): (f64, f64)) -> Option<Rect> {
    let left = x_of(rect, window, from).max(rect.left());
    let right = x_of(rect, window, to).min(rect.right());
    (right > left).then(|| Rect::from_min_max(pos2(left, rect.top()), pos2(right, rect.bottom())))
}

/// Where a section starts on a big waveform: a line in its colour and its
/// name on a tag in that colour at the foot of the line. The tag's rect,
/// for its clicks; `None` when the start is out of view.
pub fn start_mark(
    painter: &egui::Painter,
    rect: Rect,
    x: f32,
    colour: Color32,
    name: &str,
) -> Option<Rect> {
    if x < rect.left() || x > rect.right() {
        return None;
    }
    painter.line_segment(
        [pos2(x, rect.top()), pos2(x, rect.bottom())],
        Stroke::new(1.5, colour),
    );
    let font = toolkit::sans(Type::MICRO);
    let ink = toolkit::ink::on(colour);
    let text = painter.layout_no_wrap(name.to_owned(), font, ink);
    let size = vec2(text.size().x + 2.0 * Space::S, STRIP);
    let tag = Rect::from_min_size(pos2(x, rect.bottom() - size.y), size);
    painter.rect_filled(tag, 0.0, colour);
    painter.galley(tag.min + vec2(Space::S, Space::XS), text, ink);
    Some(tag)
}

/// A bar line's number within its section, small at the top right of the
/// line; left out where `spacing` (pixels between bar lines) has no room.
pub fn bar_number(
    painter: &egui::Painter,
    rect: Rect,
    (x, spacing): (f32, f32),
    number: i64,
    ink: Color32,
) {
    if spacing < NUMBER_ROOM || x < rect.left() || x > rect.right() {
        return;
    }
    painter.text(
        pos2(x + Space::XS, rect.top() + Space::XS),
        egui::Align2::LEFT_TOP,
        number.to_string(),
        toolkit::sans(Type::MICRO),
        ink,
    );
}

/// One block of the strip under an overview: from and to (seconds), its
/// colour and its name.
pub struct Block<'a> {
    pub span: (f64, f64),
    pub colour: Color32,
    pub name: &'a str,
}

/// The strip of section blocks in `strip`, which shows the seconds of
/// `window`: each block in its colour, its name in it where it fits.
pub fn strip(painter: &egui::Painter, strip: Rect, window: (f64, f64), blocks: &[Block<'_>]) {
    let font = toolkit::sans(Type::MICRO);
    for block in blocks {
        let Some(at) = span_rect(strip, window, block.span) else {
            continue;
        };
        painter.rect_filled(at.shrink2(vec2(0.5, 0.0)), 0.0, block.colour);
        let ink = toolkit::ink::on(block.colour);
        let room = at.width() - 2.0 * Space::XS;
        let fits = |text: &str| {
            painter
                .layout_no_wrap(text.to_owned(), font.clone(), ink)
                .size()
                .x
                <= room
        };
        let shown = crate::cue_look::crop(block.name, fits);
        if !shown.is_empty() {
            painter.text(
                pos2(at.left() + Space::XS, at.center().y),
                egui::Align2::LEFT_CENTER,
                shown,
                font.clone(),
                ink,
            );
        }
    }
}

/// `rect` split for an overview with a strip of sections under it: the
/// waveform's part and the strip's. Without sections the waveform keeps it
/// all.
pub fn split(rect: Rect, with_strip: bool) -> (Rect, Option<Rect>) {
    if !with_strip || rect.height() <= 2.0 * STRIP {
        return (rect, None);
    }
    let wave = Rect::from_min_max(rect.min, pos2(rect.right(), rect.bottom() - STRIP));
    let under = Rect::from_min_max(pos2(rect.left(), wave.bottom()), rect.max);
    (wave, Some(under))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_overview_gives_the_strip_its_foot_only_with_sections() {
        let rect = Rect::from_min_size(pos2(0.0, 0.0), vec2(100.0, 40.0));
        assert_eq!(split(rect, false), (rect, None));
        let (wave, under) = split(rect, true);
        let under = under.unwrap();
        assert!((wave.height() + under.height() - 40.0).abs() < 1e-3);
        assert!((under.height() - STRIP).abs() < 1e-3);
        assert!((under.top() - wave.bottom()).abs() < 1e-3);
        let low = Rect::from_min_size(pos2(0.0, 0.0), vec2(100.0, STRIP));
        assert_eq!(split(low, true), (low, None), "too low to share");
    }

    #[test]
    fn a_span_shows_only_its_part_of_the_window() {
        let rect = Rect::from_min_size(pos2(0.0, 0.0), vec2(100.0, 10.0));
        let part = span_rect(rect, (0.0, 10.0), (5.0, 20.0)).unwrap();
        assert!((part.left() - 50.0).abs() < 1e-3 && (part.right() - 100.0).abs() < 1e-3);
        assert_eq!(span_rect(rect, (0.0, 10.0), (12.0, 20.0)), None);
    }

    #[test]
    fn a_tinted_waveform_is_one_colour() {
        let style = WaveStyle {
            mode: WaveMode::Spectrum,
            colors: [Color32::RED, Color32::GREEN, Color32::BLUE],
            direct: true,
        };
        let tint = tinted(&style, Color32::YELLOW);
        assert_eq!(tint.mode, WaveMode::Mono);
        assert_eq!(tint.colors, [Color32::YELLOW; 3]);
        assert!(tint.direct);
    }
}
