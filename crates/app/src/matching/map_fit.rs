//! How big the correlation map's cells are: the whole map fits the room it
//! has, across and down, with square cells no smaller than a readable
//! minimum (past that, the map scrolls).

use eframe::egui::{Vec2, vec2};

/// Room on the left for the row labels.
pub const MAP_LEFT: f32 = 78.0;
/// Room on top for the slanted column labels.
pub const MAP_TOP: f32 = 64.0;
/// Room left around the cells.
pub const MAP_PAD: f32 = 4.0;
/// The smallest cell: below this the map scrolls instead.
pub const MIN_CELL: f32 = 16.0;
/// The largest cell, for a map of only a few dimensions.
pub const MAX_CELL: f32 = 40.0;
/// A cell this wide shows its number; smaller ones only their colour.
pub const NUMBER_CELL: f32 = 26.0;
/// The labels' font size at full size and at the smallest.
const LABEL_SIZE: f32 = 10.5;
const SMALL_LABEL_SIZE: f32 = 9.0;

/// How the map is drawn.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MapFit {
    /// A cell's side, in points.
    pub cell: f32,
    /// The cells carry their number.
    pub numbers: bool,
    /// The labels' font size.
    pub label: f32,
}

impl MapFit {
    /// The map's whole size: labels and `count` cells across and down.
    pub fn size(&self, count: usize) -> Vec2 {
        let side = self.cell * count as f32;
        vec2(MAP_LEFT + side + MAP_PAD, MAP_TOP + side + MAP_PAD)
    }
}

/// The map of `count` dimensions in `room` (the width and the height left
/// for it): the biggest square cell that fits both ways, a whole number of
/// points, between `MIN_CELL` and `MAX_CELL`.
pub fn fit(room: Vec2, count: usize) -> MapFit {
    let n = count.max(1) as f32;
    let across = (room.x - MAP_LEFT - MAP_PAD) / n;
    let down = (room.y - MAP_TOP - MAP_PAD) / n;
    let cell = across.min(down).floor().clamp(MIN_CELL, MAX_CELL);
    MapFit {
        cell,
        numbers: cell >= NUMBER_CELL,
        label: (cell * 0.75).clamp(SMALL_LABEL_SIZE, LABEL_SIZE),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_map_fits_the_tighter_of_width_and_height() {
        let wide = fit(vec2(1800.0, 700.0), 35);
        assert!(wide.size(35).y <= 700.0, "the height decides");
        assert_eq!(wide.cell, 18.0);
        let tall = fit(vec2(700.0, 1800.0), 35);
        assert!(tall.size(35).x <= 700.0, "the width decides");
        assert_eq!(tall.cell, 17.0);
    }

    #[test]
    fn cells_stay_square_and_whole() {
        let f = fit(vec2(1001.0, 999.0), 35);
        assert_eq!(f.cell, f.cell.floor());
        assert!(f.size(35).x <= 1001.0 && f.size(35).y <= 999.0);
    }

    #[test]
    fn a_small_room_keeps_the_minimum_cell_and_scrolls() {
        let f = fit(vec2(300.0, 200.0), 35);
        assert_eq!(f.cell, MIN_CELL);
        assert!(f.size(35).x > 300.0, "past the room: the map scrolls");
        assert!(!f.numbers, "colour only");
        assert_eq!(f.label, 12.0_f32.clamp(SMALL_LABEL_SIZE, LABEL_SIZE));
    }

    #[test]
    fn a_few_dimensions_do_not_make_giant_cells() {
        assert_eq!(fit(vec2(2000.0, 2000.0), 3).cell, MAX_CELL);
    }

    #[test]
    fn numbers_show_only_in_cells_big_enough_for_them() {
        let room = |cell: f32| vec2(MAP_LEFT + MAP_PAD + cell * 10.0, 4000.0);
        assert!(fit(room(NUMBER_CELL), 10).numbers);
        assert!(!fit(room(NUMBER_CELL - 1.0), 10).numbers);
        assert_eq!(fit(room(NUMBER_CELL), 10).label, LABEL_SIZE);
    }

    #[test]
    fn no_dimensions_and_no_room_do_not_break_it() {
        assert_eq!(fit(vec2(0.0, 0.0), 0).cell, MIN_CELL);
        assert_eq!(fit(vec2(f32::INFINITY, 300.0), 35).cell, MIN_CELL);
    }
}
