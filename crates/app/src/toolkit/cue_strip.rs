//! A row of hotcue slots: a set cue is a bar in its colour with its number,
//! an empty slot stays grey.

use eframe::egui::{Align2, Color32, CornerRadius, Rect, Sense, Ui, pos2, vec2};

use super::{ink_on, palette, sans};

const HEIGHT: f32 = 16.0;
const GAP: f32 = 2.0;

/// Draws one slot per entry across the available width. Returns the slot
/// clicked, if any.
pub fn cue_strip(ui: &mut Ui, cues: &[Option<Color32>]) -> Option<usize> {
    let p = palette();
    let width = ui.available_width();
    let (rect, response) = ui.allocate_exact_size(vec2(width, HEIGHT), Sense::click());
    if cues.is_empty() {
        return None;
    }
    let slot = slot_width(width, cues.len());
    let painter = ui.painter_at(rect);
    let pointer = response.hover_pos();
    let mut clicked = None;
    for (i, cue) in cues.iter().enumerate() {
        let left = rect.left() + i as f32 * (slot + GAP);
        let r = Rect::from_min_size(pos2(left, rect.top()), vec2(slot, HEIGHT));
        let hovered = pointer.is_some_and(|at| r.contains(at));
        let fill = match (cue, hovered) {
            (Some(c), false) => *c,
            (Some(c), true) => super::darker(*c, 0.15),
            (None, true) => p.control_hover,
            (None, false) => p.control,
        };
        painter.rect_filled(r, CornerRadius::same(1), fill);
        let ink = if cue.is_some() {
            ink_on(fill)
        } else {
            p.text_faint
        };
        painter.text(
            r.left_center() + vec2(5.0, 0.0),
            Align2::LEFT_CENTER,
            (i + 1).to_string(),
            sans(10.0),
            ink,
        );
        if hovered && response.clicked() {
            clicked = Some(i);
        }
    }
    clicked
}

/// The width of each of `count` slots sharing `width` with gaps between them.
pub fn slot_width(width: f32, count: usize) -> f32 {
    if count == 0 {
        return 0.0;
    }
    ((width - GAP * (count - 1) as f32) / count as f32).max(0.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slots_and_gaps_fill_the_width() {
        let w = slot_width(334.0, 8);
        assert!((w * 8.0 + GAP * 7.0 - 334.0).abs() < 1e-3);
        assert!(slot_width(5.0, 8).abs() < 1e-6);
        assert!(slot_width(100.0, 0).abs() < 1e-6);
    }
}
