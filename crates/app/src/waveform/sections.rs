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

/// How many bands a block's fade is drawn in: enough for its curve.
const FADE_BANDS: u32 = 6;
/// How far down a block the foot of its name stands.
const NAME_FOOT: f32 = 0.8;

/// How much of its colour a block shows `down` (0 to 1) from its top: clear
/// there, gathering towards the foot, so that the name over it reads.
fn fade(down: f32) -> f32 {
    down.clamp(0.0, 1.0).powf(1.5)
}

/// The colour at a block's foot: `colour`, or as much darker as the name in
/// `ink` needs (a pale one).
fn foot(colour: Color32, ink: Color32) -> Color32 {
    let behind = |c: Color32| Color32::BLACK.lerp_to_gamma(c, fade(NAME_FOOT));
    let mut foot = colour;
    while toolkit::ink::ratio(ink, behind(foot)) < toolkit::ink::BODY_RATIO {
        foot = Color32::BLACK.lerp_to_gamma(foot, 0.95);
    }
    foot
}

/// A block's fill in `rect`: clear at its top, `foot` at its foot.
fn faded(rect: Rect, foot: Color32) -> egui::Mesh {
    let mut mesh = egui::Mesh::default();
    for band in 0..=FADE_BANDS {
        let down = band as f32 / FADE_BANDS as f32;
        let y = egui::lerp(rect.y_range(), down);
        let colour = foot.gamma_multiply(fade(down));
        mesh.colored_vertex(pos2(rect.left(), y), colour);
        mesh.colored_vertex(pos2(rect.right(), y), colour);
        if band > 0 {
            let at = 2 * band;
            mesh.add_triangle(at - 2, at - 1, at);
            mesh.add_triangle(at - 1, at + 1, at);
        }
    }
    mesh
}

/// The strip of section blocks in `strip`, which shows the seconds of
/// `window`: each block rises from its colour at the foot to nothing at the
/// top, its name in it where it fits.
pub fn strip(painter: &egui::Painter, strip: Rect, window: (f64, f64), blocks: &[Block<'_>]) {
    let font = toolkit::sans(Type::MICRO);
    let ink = toolkit::ink::on(Color32::BLACK);
    for block in blocks {
        let Some(at) = span_rect(strip, window, block.span) else {
            continue;
        };
        let fill = faded(at.shrink2(vec2(0.5, 0.0)), foot(block.colour, ink));
        painter.add(egui::Shape::mesh(fill));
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
    fn a_block_is_clear_at_its_top_and_in_its_colour_at_its_foot() {
        let rect = Rect::from_min_size(pos2(10.0, 20.0), vec2(50.0, STRIP));
        let mesh = faded(rect, Color32::RED);
        assert!(mesh.is_valid());
        assert_eq!(mesh.calc_bounds(), rect);
        assert_eq!(mesh.vertices[0].color.a(), 0);
        assert_eq!(mesh.vertices.last().unwrap().color, Color32::RED);
        let alphas: Vec<u8> = mesh.vertices.iter().map(|v| v.color.a()).collect();
        assert!(alphas.is_sorted());
    }

    /// The name reads over every part's colour; only a pale one is darkened
    /// for it.
    #[test]
    fn the_name_reads_on_every_part() {
        use fades_analysis::section_map::PartKind;
        let ink = toolkit::ink::on(Color32::BLACK);
        for kind in [
            PartKind::Intro,
            PartKind::Groove,
            PartKind::Build,
            PartKind::Drop,
            PartKind::Down,
            PartKind::Break,
            PartKind::Vocal,
            PartKind::Chorus,
            PartKind::Bridge,
            PartKind::Outro,
        ] {
            let colour = crate::theme::section(Some(kind));
            assert_eq!(foot(colour, ink), colour, "{kind:?} keeps its own");
        }
        let own = crate::theme::section(None);
        assert_ne!(foot(own, ink), own);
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
