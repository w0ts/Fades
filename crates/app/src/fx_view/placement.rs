//! Where an FX side's units sit in its card. One unit spreads over the
//! card's whole width. Two units (4 FX units in all) go side by side, each
//! at its normal width, when the card holds both; one over the other
//! otherwise. The right side's units sit against its right edge.

/// Room between two units side by side, in item gaps: a line in its
/// middle, as tall a space as the line between two stacked units.
const BETWEEN_GAPS: f32 = 3.0;

/// Where one unit of a side sits, measured from the card's left edge.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct Spot {
    /// Its row, 0 at the top.
    pub row: usize,
    /// Where its room starts.
    pub room_left: f32,
    /// How wide it may spread.
    pub room_width: f32,
    /// Where the unit itself starts.
    pub x: f32,
}

impl Spot {
    /// Whether it sits further right than its room's start (the right side,
    /// placed by last frame's width).
    pub fn shifted(self) -> bool {
        self.x > self.room_left
    }
}

/// The room between two units side by side.
pub(super) fn between(gap: f32) -> f32 {
    BETWEEN_GAPS * gap
}

/// Whether `count` units of `unit` width fit side by side in a card `full`
/// wide, keeping `gap` free at its right edge.
pub(super) fn one_row(count: usize, full: f32, unit: f32, gap: f32) -> bool {
    let n = count as f32;
    count > 1 && n * unit + (n - 1.0) * between(gap) + gap <= full
}

/// Where each of a side's units sits in its card, `full` wide: `widths`
/// are their widths last frame (0 before they were drawn), `unit` the
/// width of a unit side by side, `gap` the item gap. Side 0 starts its
/// units at its left edge; side 1 ends them `gap` short of its right edge.
pub(super) fn spots(side: usize, full: f32, widths: &[f32], unit: f32, gap: f32) -> Vec<Spot> {
    if one_row(widths.len(), full, unit, gap) {
        let step = unit + between(gap);
        let last = widths.len() - 1;
        widths
            .iter()
            .enumerate()
            .map(|(i, &width)| {
                let room_left = if side == 1 {
                    full - gap - unit - (last - i) as f32 * step
                } else {
                    i as f32 * step
                };
                let shift = if side == 1 && width > 0.0 {
                    (unit - width).max(0.0)
                } else {
                    0.0
                };
                Spot {
                    row: 0,
                    room_left,
                    room_width: unit,
                    x: room_left + shift,
                }
            })
            .collect()
    } else {
        widths
            .iter()
            .enumerate()
            .map(|(row, &width)| Spot {
                row,
                room_left: 0.0,
                room_width: full,
                x: units_offset(side, full, width, gap),
            })
            .collect()
    }
}

/// Where a unit spreading over a card `full` wide starts: the right side
/// (`side` 1) puts it against its right edge, `gap` short of it, by the
/// width it took last frame (`natural`, 0 before it was drawn); a unit
/// wider than the card starts at its left edge.
fn units_offset(side: usize, full: f32, natural: f32, gap: f32) -> f32 {
    if side == 1 && natural > 0.0 {
        (full - natural - gap).max(0.0)
    } else {
        0.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const GAP: f32 = 6.0;
    const UNIT: f32 = 500.0;

    fn near(a: f32, b: f32) -> bool {
        (a - b).abs() < 1e-3
    }

    #[test]
    fn the_right_units_sit_against_the_edge_by_last_frames_width() {
        // The left side always starts at its edge.
        assert!(units_offset(0, 700.0, 400.0, 6.0).abs() < f32::EPSILON);
        // The right side ends `gap` short of its card's right edge.
        assert!((units_offset(1, 700.0, 400.0, 6.0) - 294.0).abs() < f32::EPSILON);
        // Not drawn yet, or wider than the card: from the left edge.
        assert!(units_offset(1, 700.0, 0.0, 6.0).abs() < f32::EPSILON);
        assert!(units_offset(1, 700.0, 800.0, 6.0).abs() < f32::EPSILON);
    }

    #[test]
    fn two_units_go_side_by_side_only_when_both_fit() {
        // Two units, the line's room between them and the edge's gap.
        let fits = 2.0 * UNIT + between(GAP) + GAP;
        assert!(one_row(2, fits, UNIT, GAP));
        assert!(!one_row(2, fits - 1.0, UNIT, GAP));
        // A single unit always spreads over the card.
        assert!(!one_row(1, 10_000.0, UNIT, GAP));
        assert!(!one_row(0, 10_000.0, UNIT, GAP));
    }

    #[test]
    fn a_single_unit_keeps_the_whole_card() {
        let left = spots(0, 700.0, &[400.0], UNIT, GAP);
        let right = spots(1, 700.0, &[400.0], UNIT, GAP);
        for s in left.iter().chain(&right) {
            assert_eq!((s.row, s.room_left, s.room_width), (0, 0.0, 700.0));
        }
        assert!(near(left[0].x, 0.0));
        assert!(near(right[0].x, 294.0), "against the right edge");
        assert!(right[0].shifted() && !left[0].shifted());
    }

    #[test]
    fn stacked_units_each_sit_against_the_right_edge() {
        // Too narrow for two side by side: one over the other, each over
        // the whole card, each ending `gap` short of the right edge
        // whatever its own width.
        let right = spots(1, 800.0, &[520.0, 384.0], UNIT, GAP);
        assert_eq!(right.iter().map(|s| s.row).collect::<Vec<_>>(), [0, 1]);
        assert!(near(right[0].x + 520.0, 800.0 - GAP));
        assert!(near(right[1].x + 384.0, 800.0 - GAP));
        let left = spots(0, 800.0, &[520.0, 384.0], UNIT, GAP);
        assert!(
            left.iter()
                .all(|s| near(s.x, 0.0) && near(s.room_width, 800.0))
        );
    }

    #[test]
    fn side_by_side_units_start_left_on_the_left_and_end_right_on_the_right() {
        let full = 1200.0;
        let step = UNIT + between(GAP);
        let left = spots(0, full, &[UNIT, 300.0], UNIT, GAP);
        assert!(left.iter().all(|s| s.row == 0 && near(s.room_width, UNIT)));
        assert!(near(left[0].x, 0.0));
        assert!(
            near(left[1].x, step),
            "its room's start, whatever its width"
        );
        let right = spots(1, full, &[300.0, UNIT], UNIT, GAP);
        assert!(right.iter().all(|s| s.row == 0 && near(s.room_width, UNIT)));
        // The last ends `gap` short of the edge, the first one room and
        // the line's room before it, each against its room's right end.
        assert!(near(right[1].x + UNIT, full - GAP));
        assert!(near(right[0].x + 300.0, full - GAP - step));
        assert!(near(right[0].room_left, full - GAP - UNIT - step));
        assert!(right[0].shifted() && !right[1].shifted());
    }

    #[test]
    fn side_by_side_units_not_drawn_yet_start_at_their_rooms() {
        let right = spots(1, 1200.0, &[0.0, 0.0], UNIT, GAP);
        assert!(right.iter().all(|s| near(s.x, s.room_left) && !s.shifted()));
    }
}
