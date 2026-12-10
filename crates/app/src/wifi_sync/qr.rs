//! Drawing a pairing code as a QR: crisp squares of a whole number of
//! pixels, black on white (scanners need that, whatever the theme), with the
//! quiet zone of four light modules around it. The geometry is pure.

use eframe::egui::{self, Color32, Rect, Ui, Vec2, pos2, vec2};
use fades_wifisync::QrMatrix;

/// The light border around the code, in modules (the QR standard's).
pub(crate) const QUIET_ZONE: usize = 4;

/// The smallest the code is drawn, in points: large enough to scan from
/// across a desk.
pub(crate) const MIN_SIDE: f32 = 260.0;

/// A run of dark modules in one row.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Run {
    pub row: usize,
    pub col: usize,
    pub len: usize,
}

/// The dark modules as horizontal runs (fewer shapes to paint).
pub(crate) fn runs(matrix: &QrMatrix) -> Vec<Run> {
    let mut out = Vec::new();
    for (row, cells) in matrix.rows.iter().enumerate() {
        let mut col = 0;
        while col < cells.len() {
            if cells[col] {
                let start = col;
                while col < cells.len() && cells[col] {
                    col += 1;
                }
                out.push(Run {
                    row,
                    col: start,
                    len: col - start,
                });
            } else {
                col += 1;
            }
        }
    }
    out
}

/// The module size, in points, for a code drawn at `side` points on a screen
/// of `pixels_per_point`: a whole number of device pixels, never fewer than 1,
/// so no module is blurred by sharing a pixel.
pub(crate) fn module_points(side: f32, modules: usize, pixels_per_point: f32) -> f32 {
    let total = (modules + 2 * QUIET_ZONE) as f32;
    let pixels = (side * pixels_per_point / total).floor().max(1.0);
    pixels / pixels_per_point
}

/// The whole square (quiet zone included) the code takes, in points.
pub(crate) fn side_points(modules: usize, module: f32) -> f32 {
    (modules + 2 * QUIET_ZONE) as f32 * module
}

/// Draws the code, at least [`MIN_SIDE`] points wide, where `ui` is; returns
/// the rectangle it took.
pub(crate) fn show(ui: &mut Ui, matrix: &QrMatrix) -> Rect {
    let ppp = ui.ctx().pixels_per_point();
    let module = module_points(
        MIN_SIDE.max(ui.available_width().min(340.0)),
        matrix.size,
        ppp,
    );
    let side = side_points(matrix.size, module);
    let (rect, _) = ui.allocate_exact_size(Vec2::splat(side), egui::Sense::hover());
    // Snap to a pixel so the modules start on one.
    let origin = pos2(
        (rect.min.x * ppp).round() / ppp,
        (rect.min.y * ppp).round() / ppp,
    );
    let painter = ui.painter();
    painter.rect_filled(
        Rect::from_min_size(origin, Vec2::splat(side)),
        0.0,
        Color32::WHITE,
    );
    let inner = origin + vec2(QUIET_ZONE as f32 * module, QUIET_ZONE as f32 * module);
    for run in runs(matrix) {
        let top_left = inner + vec2(run.col as f32 * module, run.row as f32 * module);
        painter.rect_filled(
            Rect::from_min_size(top_left, vec2(run.len as f32 * module, module)),
            0.0,
            Color32::BLACK,
        );
    }
    rect
}

#[cfg(test)]
mod tests {
    use super::*;

    fn matrix(rows: &[&str]) -> QrMatrix {
        QrMatrix {
            size: rows.len(),
            rows: rows
                .iter()
                .map(|r| r.chars().map(|c| c == '#').collect())
                .collect(),
        }
    }

    #[test]
    fn dark_modules_become_the_runs_of_each_row() {
        let m = matrix(&["##.#", "....", "####", ".#.."]);
        assert_eq!(
            runs(&m),
            vec![
                Run {
                    row: 0,
                    col: 0,
                    len: 2
                },
                Run {
                    row: 0,
                    col: 3,
                    len: 1
                },
                Run {
                    row: 2,
                    col: 0,
                    len: 4
                },
                Run {
                    row: 3,
                    col: 1,
                    len: 1
                },
            ]
        );
        let dark: usize = runs(&m).iter().map(|r| r.len).sum();
        assert_eq!(dark, m.rows.iter().flatten().filter(|c| **c).count());
    }

    #[test]
    fn modules_are_whole_pixels_and_the_code_keeps_its_quiet_zone() {
        // A real code of the pairing text: 45 modules or so.
        let text = "fades-sync://192.168.1.20:5000/?s=AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA&f=0000000000000000000000000000000000000000000000000000000000000000";
        let m = QrMatrix::of_text(text).expect("the pairing text fits a QR code");
        assert!(m.size >= 29 && m.size <= 77, "version {}", m.size);
        for ppp in [1.0_f32, 2.0, 3.0] {
            let module = module_points(MIN_SIDE, m.size, ppp);
            let pixels = module * ppp;
            assert!(
                (pixels - pixels.round()).abs() < 1e-4,
                "{pixels} px at {ppp}"
            );
            assert!(pixels >= 1.0);
            let side = side_points(m.size, module);
            assert!(side <= MIN_SIDE + 1e-3, "never over the room asked for");
            assert!(side >= MIN_SIDE - (m.size + 8) as f32 / ppp, "close to it");
            // Each module is at least 3 px at a usable size: a phone can read it.
            assert!(pixels >= 3.0 || ppp < 2.0, "{pixels}");
        }
        assert_eq!(
            side_points(10, 2.0),
            36.0,
            "ten modules and four light on each side"
        );
    }

    #[test]
    fn a_tiny_room_still_draws_whole_pixels() {
        assert!((module_points(10.0, 60, 1.0) - 1.0).abs() < f32::EPSILON);
    }
}
