//! A shape given as pixels, for an icon the app does not paint itself (an
//! add-on's): drawn in one colour like the painted icons, only its alpha kept.

use std::sync::Arc;

use eframe::egui::{self, Color32, Painter, Pos2, Rect, TextureHandle, pos2, vec2};

/// A square shape: `side` × `side` alpha values, row by row (0 clear, 255
/// solid).
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Picture {
    side: usize,
    alpha: Arc<[u8]>,
}

impl Picture {
    /// `alpha` as a picture; `None` unless it holds `side` × `side` values.
    pub fn new(side: usize, alpha: Vec<u8>) -> Option<Self> {
        (side > 0 && alpha.len() == side * side).then(|| Self {
            side,
            alpha: alpha.into(),
        })
    }

    pub fn side(&self) -> usize {
        self.side
    }

    pub fn alpha(&self) -> &[u8] {
        &self.alpha
    }
}

/// Draws `picture` in `ink`, filling the square `half` points each side of
/// `c`. Its texture is made once, the first time it is drawn.
pub fn paint_picture(painter: &Painter, c: Pos2, half: f32, picture: &Picture, ink: Color32) {
    let ctx = painter.ctx();
    let id = egui::Id::unique(("picture", picture));
    let texture = ctx
        .data(|d| d.get_temp::<TextureHandle>(id))
        .unwrap_or_else(|| {
            let pixels = picture
                .alpha
                .iter()
                .map(|&a| Color32::from_white_alpha(a))
                .collect();
            let image = egui::ColorImage::new([picture.side, picture.side], pixels);
            let texture = ctx.load_texture("picture", image, egui::TextureOptions::LINEAR);
            ctx.data_mut(|d| d.insert_temp(id, texture.clone()));
            texture
        });
    painter.image(
        texture.id(),
        Rect::from_center_size(c, vec2(2.0 * half, 2.0 * half)),
        Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)),
        ink,
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_picture_holds_a_full_square() {
        assert!(Picture::new(2, vec![0, 255, 255, 0]).is_some());
        assert_eq!(Picture::new(2, vec![0, 255, 255]), None);
        assert_eq!(Picture::new(0, Vec::new()), None);
    }

    #[test]
    fn a_picture_is_drawn_in_its_ink_from_one_texture() {
        let picture = Picture::new(2, vec![0, 255, 255, 0]).expect("square");
        let ink = Color32::from_rgb(0x74, 0xAA, 0xFF);
        let ctx = egui::Context::default();
        let mut textures = 0;
        for _ in 0..2 {
            let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
                paint_picture(ui.painter(), pos2(20.0, 20.0), 8.0, &picture, ink);
            });
            textures += output
                .textures_delta
                .set
                .keys()
                .filter(|&&id| id != egui::TextureId::default()) // not the fonts'
                .count();
            output.textures_delta.clear();
            let mesh = output
                .shapes
                .iter()
                .find_map(|s| match &s.shape {
                    egui::Shape::Mesh(m) if m.texture_id != egui::TextureId::default() => {
                        Some(m.clone())
                    }
                    _ => None,
                })
                .expect("the picture's mesh");
            assert!(mesh.vertices.iter().all(|v| v.color == ink));
            let rect = mesh.calc_bounds();
            assert_eq!(
                rect,
                Rect::from_center_size(pos2(20.0, 20.0), vec2(16.0, 16.0))
            );
        }
        assert_eq!(textures, 1, "made once, then kept");
    }
}
