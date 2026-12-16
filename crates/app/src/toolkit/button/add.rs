//! The one add / new button: a painted plus in a square control, for every
//! action that makes something new (a playlist, a device, a condition).

use eframe::egui::{Response, Role, Ui, Vec2, WidgetInfo, vec2};

use super::{Button, Icon, filled_size};
use crate::i18n::tr;

/// The side of the button: compact like the other icon buttons.
pub const SIDE: f32 = 22.0;
/// The side on a touch screen: a finger.
pub const TOUCH_SIDE: f32 = 44.0;

/// The size of the add button on this platform.
#[must_use]
pub const fn size() -> Vec2 {
    let side = if cfg!(target_os = "ios") {
        TOUCH_SIDE
    } else {
        SIDE
    };
    vec2(side, side)
}

/// The add / new button. `hint` says what it makes ("New playlist"): it is
/// the tooltip and the accessible label. Click the response to act. Under
/// [`super::fill_size`] it takes the size asked for there (a row's height).
pub fn add_button(ui: &mut Ui, hint: &str) -> Response {
    let size = filled_size(ui).unwrap_or(size());
    let hint = tr(hint);
    let enabled = ui.is_enabled();
    let response = ui
        .add(Button::icon(Icon::Plus).size(size))
        .on_hover_text(hint);
    response.widget_info(|| WidgetInfo::labeled(Role::Button, enabled, hint));
    response
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;

    use eframe::egui::{
        Context, Event, PointerButton, Pos2, RawInput, Rect, Shape, Ui, UiBuilder,
        epaint::RectShape,
    };

    use super::*;
    use crate::toolkit::ink::ratio;

    /// What the button painted in the last of a few frames: its fill, the
    /// two bars of the plus, and its rectangle.
    struct Painted {
        fill: RectShape,
        bars: Vec<RectShape>,
        rect: Rect,
    }

    fn paint(hover: bool, press: bool, enabled: bool) -> Painted {
        let ctx = Context::default();
        ctx.set_fonts(crate::theme::fonts());
        let at = Cell::new(Rect::NOTHING);
        let mut last = Vec::new();
        for frame in 0..4 {
            let mut events = Vec::new();
            if frame > 0 && (hover || press) {
                let pos = at.get().center();
                events.push(Event::PointerMoved(pos));
                if press {
                    events.push(Event::PointerButton {
                        pos,
                        button: PointerButton::Primary,
                        pressed: true,
                        modifiers: eframe::egui::Modifiers::NONE,
                    });
                }
            }
            let input = RawInput {
                events,
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(200.0, 100.0))),
                ..RawInput::default()
            };
            let mut output = ctx.run_ui(input, |ui: &mut Ui| {
                ui.scope_builder(UiBuilder::new().sense(eframe::egui::Sense::hover()), |ui| {
                    ui.add_enabled_ui(enabled, |ui| {
                        at.set(add_button(ui, "New thing").rect);
                    });
                });
            });
            output.textures_delta.clear();
            last = output.shapes.into_iter().map(|c| c.shape).collect();
        }
        let rects: Vec<RectShape> = last
            .into_iter()
            .filter_map(|s| match s {
                Shape::Rect(r) => Some(r),
                _ => None,
            })
            .collect();
        let rect = at.get();
        let fill = rects
            .iter()
            .find(|r| r.rect.size() == rect.size())
            .expect("the button's fill")
            .clone();
        let bars = rects
            .iter()
            .filter(|r| r.rect.size() != rect.size())
            .cloned()
            .collect();
        Painted { fill, bars, rect }
    }

    #[test]
    fn it_paints_a_plus_of_two_crossing_bars_in_the_middle() {
        let p = paint(false, false, true);
        assert_eq!(p.bars.len(), 2, "{:?}", p.bars);
        let (a, b) = (p.bars[0].rect, p.bars[1].rect);
        assert!(a.width() > a.height() && b.height() > b.width(), "a cross");
        assert_eq!(a.center(), b.center(), "crossing");
        assert!((a.center() - p.rect.center()).length() < 0.5, "centred");
        assert_eq!(a.size(), vec2(b.height(), b.width()), "equal arms");
    }

    #[test]
    fn it_is_a_finger_tall_on_touch_and_compact_elsewhere() {
        const { assert!(TOUCH_SIDE >= 44.0) };
        const { assert!(SIDE < TOUCH_SIDE) };
        let p = paint(false, false, true);
        assert_eq!(p.rect.size(), size());
        if cfg!(target_os = "ios") {
            assert!(p.rect.width() >= 44.0 && p.rect.height() >= 44.0);
        }
    }

    #[test]
    fn the_plus_reads_on_its_fill_in_every_state() {
        for (name, hover, press, enabled) in [
            ("idle", false, false, true),
            ("hover", true, false, true),
            ("pressed", true, true, true),
        ] {
            let p = paint(hover, press, enabled);
            let seen = ratio(p.bars[0].fill, p.fill.fill);
            assert!(
                seen >= crate::contrast_audit::MIN_RATIO,
                "{name}: the plus is {seen:.2}:1 on its fill"
            );
        }
    }

    #[test]
    fn a_disabled_plus_is_dimmer_than_a_live_one_but_still_drawn() {
        let live = paint(false, false, true);
        let off = paint(false, false, false);
        let (live, off) = (
            ratio(live.bars[0].fill, live.fill.fill),
            ratio(off.bars[0].fill, off.fill.fill),
        );
        assert!(off < live && off > 1.5, "{off:.2} against {live:.2}");
    }

    #[test]
    fn hover_and_press_change_the_fill() {
        let idle = paint(false, false, true).fill.fill;
        let hover = paint(true, false, true).fill.fill;
        let press = paint(true, true, true).fill.fill;
        assert_ne!(idle, hover);
        assert_ne!(hover, press);
    }
}
