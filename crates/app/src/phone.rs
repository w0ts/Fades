//! The phone: a touch screen small enough that the interface is drawn a
//! little smaller (tablets and desktops keep their own size).

use eframe::egui::epaint::MarginF32;
use eframe::egui::{Context, Id, Vec2};

use crate::theme;

/// A screen whose shortest side (in points, before any zoom) is under this is
/// a phone: an iPhone in landscape is about 402, an iPad's shortest side 820.
pub const PHONE_SHORTEST_SIDE: f32 = 500.0;
/// The zoom of the interface on the phone the layout was drawn for (an
/// iPhone 16 Pro held wide): a canvas of 1028 x 473 points.
pub const PHONE_ZOOM: f32 = 0.85;
/// The short side of the canvas a phone is zoomed to, in the app's points:
/// every phone gets the zoom that makes its short side this tall, so the
/// layout, built for this height, has its room on a small phone and a big one.
pub const CANVAS_SHORT_SIDE: f32 = 402.0 / PHONE_ZOOM;
/// The least and the most a phone is zoomed (a phone is told by its zoom
/// being under the tablet's, so the most is under 1).
pub const MIN_ZOOM: f32 = 0.7;
pub const MAX_ZOOM: f32 = 0.95;
/// The least a touch target is on the screen, in points.
pub const MIN_TARGET: f32 = 36.0;

/// The height of a control on the screen that a modal screen's leave button
/// keeps, in the system's points (iOS's 44).
pub const TOUCH_TARGET: f32 = 44.0;

/// What a phone's layout measures, which follows from its zoom: a row of
/// controls, the margin above the home indicator, a screen corner's radius.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Metrics {
    pub zoom: f32,
    /// The height of a row of controls, in the app's (zoomed) points: never
    /// under `MIN_TARGET` as it is on the screen (42.5 x 0.85 = 36.1).
    pub row: f32,
    /// How far above the screen's bottom edge the controls end (8 on the
    /// screen): the home indicator is a thin bar and taps beside it work, so
    /// the controls do not keep the whole inset (21).
    pub edge: f32,
    /// The radius of the screen's corners (24 on an iPhone 16 Pro) in the
    /// app's points: content that is no control may come this close.
    pub corner: f32,
}

impl Metrics {
    pub fn at(zoom: f32) -> Self {
        let zoom = zoom.clamp(MIN_ZOOM, MAX_ZOOM);
        Self {
            zoom,
            row: (MIN_TARGET / zoom * 2.0).ceil() / 2.0,
            edge: 8.0 / zoom,
            corner: 24.0 / zoom,
        }
    }
}

/// The metrics of the phone the tests are drawn for (`PHONE_ZOOM`).
#[cfg(test)]
pub fn test_metrics() -> Metrics {
    Metrics::at(PHONE_ZOOM)
}

/// The metrics of this frame's zoom.
pub fn metrics(ctx: &Context) -> Metrics {
    Metrics::at(ctx.zoom_factor())
}

/// The side of the screen the Dynamic Island is on. The phone's orientation
/// is locked (`UIInterfaceOrientationLandscapeRight` in `UIKit`'s naming: the
/// home indicator on the right, so the top of the phone, the island, on the
/// left; see `scripts/ios-bundle.sh`), so it is always the left.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side {
    Left,
    Right,
}

/// Where the Dynamic Island is: `Side::Left`, the orientation being locked.
pub const fn island_side() -> Side {
    Side::Left
}

/// The side opposite the island: the system reports the same inset there,
/// and the meter strip stands in it.
pub const fn meter_side() -> Side {
    match island_side() {
        Side::Left => Side::Right,
        Side::Right => Side::Left,
    }
}

/// The least width of the meter strip (three meters and room for a finger),
/// in the app's zoomed points, where the system reports a smaller inset.
pub const MIN_STRIP_WIDTH: f32 = 60.0;

/// The width of the meter strip for the system's inset on its side.
pub fn strip_width(inset: f32) -> f32 {
    inset.max(MIN_STRIP_WIDTH)
}

/// How far from each edge of the screen a phone's drawing stays.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Margins {
    /// For everything tappable: the system's safe area as reported (touches
    /// in the system's edge zones never reach the app; the Dynamic Island
    /// and the home indicator sit there).
    pub controls: MarginF32,
    /// For wide content that is no control: the system's inset, but never
    /// more than the corner's radius.
    pub content: MarginF32,
}

/// The margins of a phone for the system's safe-area `insets` (in the app's
/// zoomed points) at the zoom `m`. The system reports a landscape phone's left and right
/// insets alike, though the island is on one side only (`island_side`):
/// `controls` keep the full inset on the island's side, and on the other the
/// meter strip's width, which is the inset (`strip_width`).
pub fn phone_margins(insets: MarginF32, m: Metrics) -> Margins {
    let near = |inset: f32| inset.clamp(0.0, m.corner);
    let mut controls = insets;
    controls.bottom = insets.bottom.min(m.edge);
    match meter_side() {
        Side::Right => controls.right = strip_width(insets.right),
        Side::Left => controls.left = strip_width(insets.left),
    }
    Margins {
        controls,
        content: MarginF32 {
            left: near(insets.left),
            right: near(insets.right),
            top: near(insets.top),
            bottom: near(insets.bottom),
        },
    }
}

/// Whether a screen of `size` points (as the system reports it, before the
/// app's zoom) is a phone.
pub fn is_phone(size: Vec2) -> bool {
    size.x > 0.0 && size.y > 0.0 && size.x.min(size.y) < PHONE_SHORTEST_SIDE
}

/// The zoom a screen of `size` points gets in the compact hub.
pub fn zoom_for(size: Vec2, compact_hub: bool) -> f32 {
    if compact_hub && is_phone(size) {
        // To the hundredth: the zoom is stored and compared as it is.
        let zoom = (size.x.min(size.y) / CANVAS_SHORT_SIDE).clamp(MIN_ZOOM, MAX_ZOOM);
        (zoom * 100.0).round() / 100.0
    } else {
        theme::TOUCH_ZOOM
    }
}

fn state_id() -> Id {
    Id::unique("fades-phone-scale")
}

/// Whether this frame draws for a phone (`sync` decided it).
pub fn on(ctx: &Context) -> bool {
    ctx.data(|d| d.get_temp::<bool>(state_id()))
        .unwrap_or(false)
}

/// The native size the last steady frame measured and the zoom that frame
/// had.
#[derive(Clone, Copy)]
struct Seen {
    native: Vec2,
    zoom: f32,
}

fn seen_id() -> Id {
    Id::unique("fades-phone-seen")
}

/// Decides whether the screen is a phone and, when that changed, sets the
/// zoom; elsewhere nothing is ever touched.
pub fn sync(ctx: &Context, compact_hub: bool) -> bool {
    // The window's size as the system reports it: the zoom is divided out of
    // the content rectangle. The rectangle follows a changed zoom a frame or
    // two late, so only a frame at the zoom of the one before it measures:
    // after a change the last measurement stands (else the zoom would chase
    // its own tail).
    let current = ctx.zoom_factor();
    let last = ctx.data(|d| d.get_temp::<Seen>(seen_id()));
    let steady = last.is_none_or(|s| (s.zoom - current).abs() <= f32::EPSILON);
    let native = match last {
        Some(s) if !steady => s.native,
        _ => ctx.viewport_rect().size() * current,
    };
    ctx.data_mut(|d| {
        d.insert_temp(
            seen_id(),
            Seen {
                native,
                zoom: current,
            },
        )
    });
    let zoom = zoom_for(native, compact_hub);
    let phone = zoom < theme::TOUCH_ZOOM;
    let changed = phone != on(ctx);
    if changed {
        ctx.data_mut(|d| d.insert_temp(state_id(), phone));
    }
    // A phone's zoom follows its size (a different phone, or the window
    // resized); nothing is set while it is as it should be.
    if changed || (phone && (zoom - current).abs() > f32::EPSILON) {
        apply(ctx, zoom, phone);
    }
    phone
}

fn apply(ctx: &Context, zoom: f32, phone: bool) {
    if phone {
        ctx.set_zoom_factor(zoom);
    } else {
        ctx.set_zoom_factor(theme::TOUCH_ZOOM);
        theme::apply(ctx);
    }
    ctx.request_repaint();
}

#[cfg(test)]
mod tests {
    use super::*;
    use eframe::egui::vec2;

    const M: Metrics = Metrics {
        zoom: PHONE_ZOOM,
        row: 42.5,
        edge: 8.0 / PHONE_ZOOM,
        corner: 24.0 / PHONE_ZOOM,
    };

    fn edges(left: f32, right: f32, bottom: f32) -> MarginF32 {
        MarginF32 {
            left,
            right,
            top: 0.0,
            bottom,
        }
    }

    #[test]
    fn controls_keep_the_whole_inset_and_content_at_most_a_corner() {
        let insets = edges(62.0 / PHONE_ZOOM, 62.0 / PHONE_ZOOM, 21.0 / PHONE_ZOOM);
        let m = phone_margins(insets, M);
        assert_eq!(m.controls.left, insets.left);
        assert_eq!(m.controls.right, insets.right);
        assert_eq!(m.controls.bottom, M.edge);
        assert_eq!(island_side(), Side::Left);
        assert_eq!(meter_side(), Side::Right);
        assert_eq!(strip_width(0.0), MIN_STRIP_WIDTH);
        assert_eq!(
            phone_margins(MarginF32::ZERO, M).controls.right,
            MIN_STRIP_WIDTH
        );
        assert_eq!(m.content.left, M.corner);
        assert_eq!(m.content.right, M.corner);
        // The home indicator's room is already under a corner's radius.
        assert_eq!(m.content.bottom, 21.0 / PHONE_ZOOM);
        assert_eq!(phone_margins(edges(0.0, 0.0, 3.0), M).controls.bottom, 3.0);
        assert_eq!(m.content.top, 0.0);
    }

    #[test]
    fn content_never_has_more_margin_than_controls_and_no_inset_means_none() {
        for left in [0.0, 5.0, 24.0, 80.0] {
            let m = phone_margins(edges(left, 0.0, 30.0), M);
            assert!(m.content.left <= m.controls.left);
            assert!(m.controls.bottom <= m.content.bottom);
            assert_eq!(m.content.right, 0.0);
        }
        let none = phone_margins(MarginF32::ZERO, M);
        assert_eq!(none.content, MarginF32::ZERO);
    }

    #[test]
    fn a_phone_is_a_screen_with_a_short_side_under_the_limit() {
        assert!(is_phone(vec2(874.0, 402.0)));
        assert!(is_phone(vec2(402.0, 874.0)));
        assert!(!is_phone(vec2(1180.0, 820.0)));
        assert!(!is_phone(vec2(820.0, 1180.0)));
        assert!(!is_phone(vec2(1500.0, 860.0)));
        assert!(!is_phone(vec2(0.0, 0.0)));
    }

    #[test]
    fn only_a_phone_in_the_compact_hub_is_scaled() {
        assert_eq!(zoom_for(vec2(874.0, 402.0), true), PHONE_ZOOM);
        assert_eq!(zoom_for(vec2(874.0, 402.0), false), theme::TOUCH_ZOOM);
        assert_eq!(zoom_for(vec2(1180.0, 820.0), true), theme::TOUCH_ZOOM);
        assert_eq!(zoom_for(vec2(820.0, 1180.0), true), theme::TOUCH_ZOOM);
    }
}
