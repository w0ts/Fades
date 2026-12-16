//! How a track's sections paint over and under its waveforms: the strip of
//! coloured blocks along a waveform's edge and under the overview, the bar
//! numbers within a section and the waveform tinted in a
//! section's colour. Which sections, where and in what colour is decided
//! in `crate::track_sections`; this only paints.

use eframe::egui::{self, Color32, Rect, pos2, vec2};

use super::{Edge, WaveMode, WaveStyle, x_of};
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

/// A bar line's number within its section, small at the right of the line,
/// at its `edge`; left out where `spacing` (pixels between bar lines) has no room.
pub fn bar_number(
    painter: &egui::Painter,
    (rect, edge): (Rect, Edge),
    (x, spacing): (f32, f32),
    number: i64,
    ink: Color32,
) {
    if spacing < NUMBER_ROOM || x < rect.left() || x > rect.right() {
        return;
    }
    let (y, align) = match edge {
        Edge::Top => (rect.top() + Space::XS, egui::Align2::LEFT_TOP),
        Edge::Foot => (rect.bottom() - Space::XS, egui::Align2::LEFT_BOTTOM),
    };
    painter.text(
        pos2(x + Space::XS, y),
        align,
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

/// A fill of `rect`, the same along it, going from its inner side to its
/// `edge`: `colours` are those at its left and right, that far (0 to 1)
/// towards the edge.
fn banded(rect: Rect, edge: Edge, colours: impl Fn(f32) -> [Color32; 2]) -> egui::Mesh {
    let mut mesh = egui::Mesh::default();
    for band in 0..=FADE_BANDS {
        let down = band as f32 / FADE_BANDS as f32;
        let y = match edge {
            Edge::Foot => egui::lerp(rect.y_range(), down),
            Edge::Top => egui::lerp(rect.y_range(), 1.0 - down),
        };
        let [left, right] = colours(down);
        mesh.colored_vertex(pos2(rect.left(), y), left);
        mesh.colored_vertex(pos2(rect.right(), y), right);
        if band > 0 {
            let at = 2 * band;
            mesh.add_triangle(at - 2, at - 1, at);
            mesh.add_triangle(at - 1, at + 1, at);
        }
    }
    mesh
}

/// A block's fill in `rect`: `foot` at its `edge`, clear at its inner side.
fn faded(rect: Rect, edge: Edge, foot: Color32) -> egui::Mesh {
    banded(rect, edge, |down| [foot.gamma_multiply(fade(down)); 2])
}

/// The ink of the blocks' names: they stand on the waveforms' dark ground.
fn name_ink() -> Color32 {
    toolkit::ink::on(Color32::BLACK)
}

/// The strip of section blocks in `strip`, which shows the seconds of
/// `window`: each block rises from its colour at the foot to nothing at the
/// top, its name in it where it fits.
pub fn strip(painter: &egui::Painter, strip: Rect, window: (f64, f64), blocks: &[Block<'_>]) {
    let font = toolkit::sans(Type::MICRO);
    let ink = name_ink();
    for block in blocks {
        let Some(at) = span_rect(strip, window, block.span) else {
            continue;
        };
        let foot = foot(block.colour, ink);
        let fill = faded(at.shrink2(vec2(BLOCK_GAP, 0.0)), Edge::Foot, foot);
        painter.add(egui::Shape::mesh(fill));
        let (text, _) = cropped(painter, block.name, &font, at.width() - 2.0 * Space::XS);
        let y = at.center().y - text.size().y / 2.0;
        painter.galley(pos2(at.left() + Space::XS, y), text, ink);
    }
}

/// Half the gap between two blocks.
const BLOCK_GAP: f32 = 0.5;

/// `name` laid out as long as `room` allows, and its width.
fn cropped(
    painter: &egui::Painter,
    name: &str,
    font: &egui::FontId,
    room: f32,
) -> (std::sync::Arc<egui::Galley>, f32) {
    let lay = |text: String| painter.layout_no_wrap(text, font.clone(), name_ink());
    let shown = crate::cue_look::crop(name, |text| lay(text.to_owned()).size().x <= room);
    let text = lay(shown);
    let width = text.size().x;
    (text, width)
}

/// From this many strips' height on, a big waveform's names are larger.
const ROOMY: f32 = 3.0;

/// The size of the names on a big waveform `height` tall.
fn name_size(height: f32) -> f32 {
    if height < ROOMY * STRIP {
        Type::MICRO
    } else {
        Type::CAPTION
    }
}

/// The strip of section blocks over a big waveform in `rect`, along its
/// `edge`.
pub fn along(rect: Rect, edge: Edge) -> Rect {
    let height = (name_size(rect.height()) + 2.0 * Space::XS).min(rect.height());
    match edge {
        Edge::Top => rect.with_max_y(rect.top() + height),
        Edge::Foot => rect.with_min_y(rect.bottom() - height),
    }
}

/// Where the marks of a big waveform go.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Sides {
    /// The waveform the sections go over (another row of the same seconds
    /// than the other marks', with stems interleaved), and its edge.
    pub sections: (Rect, Edge),
    /// The bar numbers, and the edge they go along.
    pub numbers: (Rect, Edge),
    /// The edge of the cue tags.
    pub cues: Edge,
}

impl Sides {
    /// A waveform of its own in `rect`: the sections at its foot, the rest
    /// at its top.
    pub fn alone(rect: Rect) -> Self {
        Self {
            sections: (rect, Edge::Foot),
            numbers: (rect, Edge::Top),
            cues: Edge::Top,
        }
    }

    /// A deck's half of an interleaved strip: the sections along its outer
    /// `edge` in `rect`, the bar numbers next to them, the cue tags at the
    /// other edge, by the other deck's.
    pub fn half(rect: Rect, edge: Edge) -> Self {
        let strip = along(rect, edge);
        let (inner, cues) = match edge {
            Edge::Top => (rect.with_min_y(strip.bottom()), Edge::Foot),
            Edge::Foot => (rect.with_max_y(strip.top()), Edge::Top),
        };
        Self {
            sections: (rect, edge),
            numbers: (inner, edge),
            cues,
        }
    }
}

/// How much of the waveform the ground behind a name covers.
const GROUND: f32 = 0.9;
/// How far into the strip that ground is whole.
const GROUND_FROM: f32 = 0.25;
/// How far past the name it fades out.
const GROUND_TAIL: f32 = Space::XXL;

/// Where a name `need` wide goes in a section from `x0` to `x1` on a
/// waveform that shows from `left`: at its start, or, once that has gone
/// by, at the left edge until the section's end pushes it out.
fn name_left((x0, x1): (f32, f32), need: f32, left: f32) -> f32 {
    x0.max(left).min(x1 - need).max(x0)
}

/// One section on a big waveform in `rect` showing `window`, along its
/// `edge`: its block, as under the overview, and its name, on a dark
/// ground that the waveform does not show through. The name's place, for
/// its clicks; `None` when the section is out of view.
pub fn big_block(
    painter: &egui::Painter,
    (rect, edge): (Rect, Edge),
    window: (f64, f64),
    block: &Block<'_>,
) -> Option<Rect> {
    let strip = along(rect, edge);
    let shown = span_rect(strip, window, block.span)?;
    let ends = (
        x_of(rect, window, block.span.0),
        x_of(rect, window, block.span.1),
    );
    let font = toolkit::sans(name_size(rect.height()));
    let room = ends.1 - ends.0 - 2.0 * Space::S;
    let (text, width) = cropped(painter, block.name, &font, room);
    let need = width + 2.0 * Space::S;
    let left = name_left(ends, need, rect.left());
    let name = Rect::from_x_y_ranges(left..=left + need, strip.y_range());
    let well = crate::theme::get(painter.ctx()).well;
    let ground = |down: f32| well.gamma_multiply(GROUND * (down / GROUND_FROM).min(1.0));
    let clipped = painter.with_clip_rect(shown.intersect(painter.clip_rect()));
    if width > 0.0 {
        let tail = Rect::from_x_y_ranges(name.right()..=name.right() + GROUND_TAIL, name.y_range());
        for (place, right) in [(name, 1.0), (tail, 0.0)] {
            let fill = banded(place, edge, |down| {
                [ground(down), ground(down).gamma_multiply(right)]
            });
            clipped.add(egui::Shape::mesh(fill));
        }
    }
    let ink = name_ink();
    let fill = faded(
        shown.shrink2(vec2(BLOCK_GAP, 0.0)),
        edge,
        foot(block.colour, ink),
    );
    clipped.add(egui::Shape::mesh(fill));
    let y = strip.center().y - text.size().y / 2.0;
    clipped.galley(pos2(left + Space::S, y), text, ink);
    Some(name.intersect(shown))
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
        let mesh = faded(rect, Edge::Foot, Color32::RED);
        assert!(mesh.is_valid());
        assert_eq!(mesh.calc_bounds(), rect);
        assert_eq!(mesh.vertices[0].color.a(), 0);
        assert_eq!(mesh.vertices.last().unwrap().color, Color32::RED);
        let alphas: Vec<u8> = mesh.vertices.iter().map(|v| v.color.a()).collect();
        assert!(alphas.is_sorted());
        let top = faded(rect, Edge::Top, Color32::RED);
        let edge = top.vertices.last().unwrap();
        assert_eq!((edge.pos.y, edge.color), (rect.top(), Color32::RED));
    }

    #[test]
    fn a_big_waveform_s_strip_keeps_to_its_edge_and_grows_with_it() {
        let low = Rect::from_min_size(pos2(0.0, 5.0), vec2(100.0, 2.0 * STRIP));
        let tall = Rect::from_min_size(pos2(0.0, 5.0), vec2(100.0, 8.0 * STRIP));
        assert_eq!(along(low, Edge::Top).top(), low.top());
        assert_eq!(along(low, Edge::Foot).bottom(), low.bottom());
        assert!((along(low, Edge::Foot).height() - STRIP).abs() < 1e-3);
        assert!(along(tall, Edge::Foot).height() > along(low, Edge::Foot).height());
        let tiny = Rect::from_min_size(pos2(0.0, 5.0), vec2(100.0, 6.0));
        assert_eq!(along(tiny, Edge::Top), tiny, "never past the waveform");
    }

    #[test]
    fn the_halves_of_an_interleaved_strip_mirror_each_other() {
        let rect = Rect::from_min_size(pos2(0.0, 0.0), vec2(100.0, 40.0));
        let (top, foot) = (Sides::half(rect, Edge::Top), Sides::half(rect, Edge::Foot));
        assert_eq!((top.numbers.1, top.cues), (Edge::Top, Edge::Foot));
        assert_eq!((foot.numbers.1, foot.cues), (Edge::Foot, Edge::Top));
        let strip = along(rect, Edge::Top).height();
        assert!((top.numbers.0.top() - strip).abs() < 1e-3);
        assert!((foot.numbers.0.bottom() - (40.0 - strip)).abs() < 1e-3);
    }

    #[test]
    fn a_name_waits_at_the_left_until_its_section_ends() {
        let at = |x0, x1| name_left((x0, x1), 30.0, 10.0);
        assert!((at(50.0, 200.0) - 50.0).abs() < 1e-3, "at its start");
        assert!((at(-80.0, 200.0) - 10.0).abs() < 1e-3, "start gone by");
        assert!((at(-80.0, 25.0) + 5.0).abs() < 1e-3, "pushed out");
        assert!((at(50.0, 60.0) - 50.0).abs() < 1e-3, "never before it");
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
