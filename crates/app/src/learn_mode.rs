//! Learn mode: MIDI learn started from the controls on screen. While it is
//! on, the whole interface turns black and white, every control that can
//! be mapped is outlined and the mapped ones show in yellow. A click arms a
//! control and the next control moved on the controller drives it; the
//! pointer over a control shows what drives it; a right-click opens its
//! mapping for editing; Esc lets an armed control go, then leaves.
//!
//! The views name their controls with [`tag`] as they draw them (only
//! while learn mode is on); [`overlay::show`] draws over everything at the
//! end of the frame and takes the pointer, so nothing under it moves but
//! the buttons that change the page ([`live`]).

mod details;
mod grey;
pub(crate) mod live;
pub(crate) mod overlay;

use eframe::egui::{self, Color32, Id, Pos2, Rect, Stroke, Ui};
use fades_control::Action;

/// What a mapped control shows in learn mode: the one colour on a
/// black-and-white interface.
pub(crate) const YELLOW: Color32 = Color32::from_rgb(0xFF, 0xD0, 0x1F);

/// A control on screen that can be mapped, where it was drawn.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Target {
    pub rect: Rect,
    pub action: Action,
}

fn on_id() -> Id {
    Id::unique("learn mode on")
}

fn targets_id() -> Id {
    Id::unique("learn mode targets")
}

/// Turns learn mode on or off for this frame's views; called before they
/// draw. Last frame's controls are forgotten.
pub(crate) fn begin_frame(ctx: &egui::Context, on: bool) {
    ctx.data_mut(|d| {
        d.insert_temp(on_id(), on);
        d.remove_temp::<Vec<Target>>(targets_id());
    });
    live::begin_frame(ctx, on);
}

/// Whether learn mode is on this frame.
pub(crate) fn is_on(ctx: &egui::Context) -> bool {
    ctx.data(|d| d.get_temp::<bool>(on_id()).unwrap_or(false))
}

/// Names the control drawn at `rect` as the one that does `action`, for
/// learn mode (nothing while it is off). Only its visible part counts.
pub(crate) fn tag(ui: &Ui, rect: Rect, action: Action) {
    let ctx = ui.ctx();
    // A control laid out only to keep its room cannot be learned.
    if !is_on(ctx) || !ui.is_visible() {
        return;
    }
    let rect = rect.intersect(ui.clip_rect());
    if !rect.is_positive() {
        return;
    }
    ctx.data_mut(|d| {
        d.get_temp_mut_or_default::<Vec<Target>>(targets_id())
            .push(Target { rect, action });
    });
}

/// The controls named this frame, in the order they were drawn.
pub(crate) fn take_targets(ctx: &egui::Context) -> Vec<Target> {
    ctx.data_mut(|d| d.remove_temp::<Vec<Target>>(targets_id()))
        .unwrap_or_default()
}

/// The control under `pos`: of the controls there, the smallest (a button
/// drawn inside a larger control wins).
pub(crate) fn target_at(targets: &[Target], pos: Pos2) -> Option<Target> {
    targets
        .iter()
        .filter(|t| t.rect.contains(pos))
        .min_by(|a, b| a.rect.area().total_cmp(&b.rect.area()))
        .copied()
}

/// How a control looks in learn mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Look {
    /// Nothing drives it yet: a thin light outline.
    Free,
    /// A controller drives it: yellow.
    Mapped,
    /// Waiting for a control to be moved on the controller.
    Armed,
}

pub(crate) fn look(mapped: bool, armed: bool) -> Look {
    match (armed, mapped) {
        (true, _) => Look::Armed,
        (false, true) => Look::Mapped,
        (false, false) => Look::Free,
    }
}

/// The outline and the fill a control gets for `look`; under the pointer
/// the outline thickens (the size of the control never changes).
pub(crate) fn outline(look: Look, hovered: bool) -> (Stroke, Color32) {
    let wider = if hovered { 1.0 } else { 0.0 };
    match look {
        Look::Free => (
            Stroke::new(
                1.0 + wider,
                Color32::from_gray(if hovered { 235 } else { 150 }),
            ),
            Color32::TRANSPARENT,
        ),
        Look::Mapped => (
            Stroke::new(1.5 + wider, YELLOW),
            YELLOW.gamma_multiply(0.22),
        ),
        Look::Armed => (
            Stroke::new(3.0, Color32::WHITE),
            YELLOW.gamma_multiply(0.45),
        ),
    }
}

#[cfg(test)]
mod tests {
    use eframe::egui::{pos2, vec2};

    use super::*;

    fn target(min: (f32, f32), size: f32, action: Action) -> Target {
        Target {
            rect: Rect::from_min_size(pos2(min.0, min.1), vec2(size, size)),
            action,
        }
    }

    #[test]
    fn the_smallest_control_under_the_pointer_is_the_one() {
        let big = target((0.0, 0.0), 100.0, Action::Volume { channel: 0 });
        let small = target((10.0, 10.0), 20.0, Action::Cue { deck: 0 });
        let targets = [big, small];
        assert_eq!(target_at(&targets, pos2(15.0, 15.0)), Some(small));
        assert_eq!(target_at(&targets, pos2(80.0, 80.0)), Some(big));
        assert_eq!(target_at(&targets, pos2(150.0, 15.0)), None);
    }

    #[test]
    fn mapped_shows_yellow_free_a_light_outline_and_armed_stands_out() {
        assert_eq!(look(false, false), Look::Free);
        assert_eq!(look(true, false), Look::Mapped);
        assert_eq!(look(true, true), Look::Armed);
        assert_eq!(look(false, true), Look::Armed);
        let (stroke, fill) = outline(Look::Mapped, false);
        assert_eq!(stroke.color, YELLOW);
        assert_ne!(fill, Color32::TRANSPARENT);
        let (stroke, fill) = outline(Look::Free, false);
        assert_eq!(fill, Color32::TRANSPARENT);
        assert_eq!(stroke.color.r(), stroke.color.b(), "grey, no colour");
        assert!(outline(Look::Free, true).0.width > stroke.width);
        assert!(outline(Look::Armed, false).0.width > outline(Look::Mapped, true).0.width);
    }

    #[test]
    fn controls_are_named_only_while_learn_mode_is_on() {
        let ctx = egui::Context::default();
        let action = Action::Crossfader;
        let rect = Rect::from_min_size(pos2(10.0, 10.0), vec2(30.0, 30.0));
        for on in [false, true] {
            let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
                begin_frame(ui.ctx(), on);
                tag(ui, rect, action);
                let taken = take_targets(ui.ctx());
                assert_eq!(taken.len(), usize::from(on), "on: {on}");
                assert!(take_targets(ui.ctx()).is_empty(), "taken once");
            });
            output.textures_delta.clear();
        }
    }
}
