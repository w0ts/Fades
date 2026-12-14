//! The wash behind a row of the Next list: a horizontal fill that starts
//! clear at the row's left edge and builds to `Theme::score_fill` at the
//! score's place (0 to 100 across the row's width), so its leading edge
//! marks how well the track follows. The text stays on top.

use eframe::egui::emath::GuiRounding as _;
use eframe::egui::{Color32, Mesh, Pos2, Rangef, Rect, Shape, Ui};

/// The part of `row` (its left and right edges) the wash covers for
/// `score`: from the left edge to the score's place, the score read as a
/// share of 100. None when there is nothing to paint.
pub(super) fn span(score: f64, row: Rangef) -> Option<Rangef> {
    let share = (score / 100.0).clamp(0.0, 1.0) as f32;
    let end = row.min + share * row.span().max(0.0);
    (end > row.min).then(|| Rangef::new(row.min, end))
}

/// A rectangle filled clear at its left edge, building to `fill` at its
/// right edge.
pub(super) fn mesh(rect: Rect, fill: Color32) -> Mesh {
    let mut mesh = Mesh::default();
    let corners: [(Pos2, Color32); 4] = [
        (rect.left_top(), Color32::TRANSPARENT),
        (rect.right_top(), fill),
        (rect.right_bottom(), fill),
        (rect.left_bottom(), Color32::TRANSPARENT),
    ];
    for (pos, colour) in corners {
        mesh.colored_vertex(pos, colour);
    }
    mesh.add_triangle(0, 1, 2);
    mesh.add_triangle(0, 2, 3);
    mesh
}

/// Paints the cell's part of the wash, under the cell's contents: the
/// whole row's fill, cut to the cell and the room around it the row's
/// ground covers (so cells join with no seam), inside `view`, the list's
/// visible area.
pub(super) fn paint(ui: &Ui, score: f64, row: Rangef, view: Rect, fill: Color32) {
    let ground = ui
        .max_rect()
        .expand2(0.5 * ui.spacing().item_spacing)
        .round_ui();
    let Some(span) = span(score, row) else {
        return;
    };
    let rect = Rect::from_x_y_ranges(span, ground.y_range());
    let mut painter = ui.painter().clone();
    painter.set_clip_rect(ground.intersect(view));
    painter.add(Shape::mesh(mesh(rect, fill)));
}

#[cfg(test)]
mod tests {
    use super::*;
    use eframe::egui::pos2;

    const ROW: Rangef = Rangef {
        min: 100.0,
        max: 500.0,
    };

    #[test]
    fn the_wash_ends_at_the_score_across_the_row() {
        assert_eq!(span(50.0, ROW), Some(Rangef::new(100.0, 300.0)));
        assert_eq!(span(100.0, ROW), Some(ROW));
        assert_eq!(span(25.0, ROW), Some(Rangef::new(100.0, 200.0)));
    }

    #[test]
    fn scores_out_of_range_stay_inside_the_row() {
        assert_eq!(span(140.0, ROW), Some(ROW));
        assert_eq!(span(0.0, ROW), None);
        assert_eq!(span(-5.0, ROW), None);
        assert_eq!(span(f64::NAN, ROW), None);
        assert_eq!(span(50.0, Rangef::new(10.0, 10.0)), None);
    }

    #[test]
    fn the_fill_builds_from_clear_to_the_colour_at_the_score() {
        let fill = crate::theme::DARK.score_fill;
        let rect = Rect::from_min_max(pos2(100.0, 0.0), pos2(300.0, 20.0));
        let m = mesh(rect, fill);
        assert_eq!(m.vertices.len(), 4);
        assert_eq!(m.indices.len(), 6);
        for v in &m.vertices {
            let at = |x: f32| (v.pos.x - x).abs() < 1e-3;
            let at_score = at(rect.right());
            assert!(at_score || at(rect.left()));
            let want = if at_score { fill } else { Color32::TRANSPARENT };
            assert_eq!(v.color, want, "{:?}", v.pos);
        }
    }

    #[test]
    fn the_fill_is_a_soft_wash_text_reads_on() {
        let fill = crate::theme::DARK.score_fill;
        let [_, g, _, a] = fill.to_srgba_unmultiplied();
        assert!(a < 200 && a > 100, "translucent, not a block: {a}");
        assert!(g > fill.r() && g > fill.b(), "green");
    }
}
