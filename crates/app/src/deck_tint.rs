//! The tint behind a deck's card and its mixer strip: the deck's colour, or
//! one sweep over a whole row of decks, from the left deck's colour to the
//! right one's (where the decks take the colours of their covers).

use eframe::egui::{Color32, Mesh, Rangef, Rect, Shape};

use crate::theme::Theme;

#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub(crate) enum Tint {
    #[default]
    Off,
    /// The deck's own wash (`Theme::deck_wash`).
    Deck,
    Row(Sweep),
}

/// From deck `decks[0]`'s wash at the left of `span` to `decks[1]`'s at its
/// right. Each card and strip paints its own piece, and they join.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Sweep {
    pub span: Rangef,
    pub decks: [usize; 2],
}

impl From<bool> for Tint {
    fn from(on: bool) -> Self {
        if on { Self::Deck } else { Self::Off }
    }
}

impl Tint {
    /// The tint of a row: the sweep when `covers` colour the decks and the
    /// row has both of its `decks`, across `span`.
    pub(crate) fn of_row(on: bool, covers: bool, decks: [Option<usize>; 2], span: Rangef) -> Self {
        match decks {
            [Some(left), Some(right)] if on && covers && span.span() > 0.0 => Self::Row(Sweep {
                span,
                decks: [left, right],
            }),
            _ => on.into(),
        }
    }

    /// What goes behind `rect`, a place of deck `deck`.
    pub(crate) fn shape(self, t: &Theme, deck: usize, rect: Rect) -> Shape {
        match self {
            Self::Off => Shape::Noop,
            Self::Deck => Shape::rect_filled(rect, 0.0, t.deck_wash(deck)),
            Self::Row(sweep) => Shape::mesh(sweep.mesh(t, rect)),
        }
    }
}

impl Sweep {
    /// The colour at `x`.
    fn at(&self, t: &Theme, x: f32) -> Color32 {
        let share = ((x - self.span.min) / self.span.span()).clamp(0.0, 1.0);
        let [left, right] = self.decks.map(|d| t.deck_wash(d));
        left.lerp_to_gamma(right, share)
    }

    fn mesh(&self, t: &Theme, rect: Rect) -> Mesh {
        let (left, right) = (self.at(t, rect.left()), self.at(t, rect.right()));
        let mut mesh = Mesh::default();
        mesh.colored_vertex(rect.left_top(), left);
        mesh.colored_vertex(rect.right_top(), right);
        mesh.colored_vertex(rect.right_bottom(), right);
        mesh.colored_vertex(rect.left_bottom(), left);
        mesh.add_triangle(0, 1, 2);
        mesh.add_triangle(0, 2, 3);
        mesh
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::theme::DARK;

    const SPAN: Rangef = Rangef {
        min: 100.0,
        max: 500.0,
    };

    fn place(from: f32, to: f32) -> Rect {
        Rect::from_x_y_ranges(from..=to, 0.0..=10.0)
    }

    #[test]
    fn the_sweep_goes_from_one_deck_to_the_other_and_its_pieces_join() {
        let sweep = Sweep {
            span: SPAN,
            decks: [2, 3],
        };
        let one = sweep.mesh(&DARK, place(100.0, 260.0));
        let next = sweep.mesh(&DARK, place(260.0, 500.0));
        assert_eq!(one.vertices[0].color, DARK.deck_wash(2));
        assert_eq!(one.vertices[1].color, next.vertices[0].color);
        assert_eq!(next.vertices[1].color, DARK.deck_wash(3));
        assert_ne!(one.vertices[1].color, DARK.deck_wash(2));
    }

    #[test]
    fn a_row_sweeps_only_with_the_covers_and_both_of_its_decks() {
        let both = [Some(0), Some(1)];
        let row = |on, covers, decks| Tint::of_row(on, covers, decks, SPAN);
        assert!(matches!(row(true, true, both), Tint::Row(_)));
        assert_eq!(row(true, false, both), Tint::Deck);
        assert_eq!(row(true, true, [Some(0), None]), Tint::Deck);
        assert_eq!(row(false, true, both), Tint::Off);
    }
}
