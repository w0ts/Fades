//! Pictures of what egui draws, filled offline (no window): the meshes of
//! a frame, with the textures they use (the font atlas, waveform images)
//! as the frames handed them over. For opt-in tests that write PNGs.

use std::collections::HashMap;

use eframe::egui::{self, ColorImage, TextureId, TexturesDelta, epaint};

/// The textures a context has handed over so far, as a renderer keeps them.
#[derive(Default)]
pub struct Textures(HashMap<TextureId, ColorImage>);

impl Textures {
    /// Takes in a frame's new and changed textures and lets go of the freed.
    pub fn take(&mut self, mut delta: TexturesDelta) {
        for (id, deltas) in std::mem::take(&mut delta.set) {
            for d in deltas {
                let egui::ImageData::Color(image) = d.image;
                match d.pos {
                    None => {
                        self.0.insert(id, (*image).clone());
                    }
                    Some([x0, y0]) => {
                        let Some(whole) = self.0.get_mut(&id) else {
                            continue;
                        };
                        let [w, h] = image.size;
                        for y in 0..h {
                            for x in 0..w {
                                let at = (y0 + y) * whole.size[0] + x0 + x;
                                if let Some(px) = whole.pixels.get_mut(at) {
                                    *px = image.pixels[y * w + x];
                                }
                            }
                        }
                    }
                }
            }
        }
        for id in std::mem::take(&mut delta.free) {
            self.0.remove(&id);
        }
    }

    /// The colour of texture `id` at `uv` (0 to 1 across), premultiplied,
    /// 0 to 1; white where the texture is unknown.
    fn sample(&self, id: TextureId, uv: (f32, f32)) -> [f32; 4] {
        let Some(image) = self.0.get(&id) else {
            return [1.0; 4];
        };
        let [w, h] = image.size;
        let x = ((uv.0 * w as f32) as usize).min(w.saturating_sub(1));
        let y = ((uv.1 * h as f32) as usize).min(h.saturating_sub(1));
        image.pixels[y * w + x]
            .to_array()
            .map(|c| f32::from(c) / 255.0)
    }
}

/// Fills `out` (`size` pixels, premultiplied colours 0 to 1) with the
/// meshes of `prims` at `ppp` pixels per point, each colour multiplied by
/// its texture's, drawn over what `out` holds.
pub fn fill(
    out: &mut [[f32; 4]],
    size: (usize, usize),
    prims: &[epaint::ClippedPrimitive],
    (ppp, textures): (f32, &Textures),
) {
    for prim in prims {
        let epaint::Primitive::Mesh(mesh) = &prim.primitive else {
            continue;
        };
        let clip = prim.clip_rect;
        for tri in mesh.indices.as_chunks::<3>().0 {
            let v = tri.map(|i| mesh.vertices[i as usize]);
            let p = v.map(|v| (v.pos.x * ppp, v.pos.y * ppp));
            let area =
                (p[1].0 - p[0].0) * (p[2].1 - p[0].1) - (p[1].1 - p[0].1) * (p[2].0 - p[0].0);
            if area.abs() < 1e-9 {
                continue;
            }
            let span = |k: fn(&(f32, f32)) -> f32, lo: f32, hi: f32| {
                let min = p.iter().map(k).fold(f32::MAX, f32::min).max(lo).max(0.0);
                let max = p.iter().map(k).fold(f32::MIN, f32::max).min(hi);
                (min.floor() as usize)..(max.ceil().max(0.0) as usize)
            };
            let xs = span(
                |q| q.0,
                clip.left() * ppp,
                (clip.right() * ppp).min(size.0 as f32),
            );
            let ys = span(
                |q| q.1,
                clip.top() * ppp,
                (clip.bottom() * ppp).min(size.1 as f32),
            );
            for y in ys {
                for x in xs.clone() {
                    let at = (x as f32 + 0.5, y as f32 + 0.5);
                    let w = |a: (f32, f32), b: (f32, f32)| {
                        ((b.0 - a.0) * (at.1 - a.1) - (b.1 - a.1) * (at.0 - a.0)) / area
                    };
                    let weights = [w(p[1], p[2]), w(p[2], p[0]), w(p[0], p[1])];
                    if weights.iter().any(|&k| k < 0.0) {
                        continue;
                    }
                    let mix = |f: &dyn Fn(&epaint::Vertex) -> f32| {
                        (0..3).map(|n| weights[n] * f(&v[n])).sum::<f32>()
                    };
                    let uv = (mix(&|v| v.uv.x), mix(&|v| v.uv.y));
                    let texel = textures.sample(mesh.texture_id, uv);
                    let src: [f32; 4] = std::array::from_fn(|k| {
                        mix(&|v| f32::from(v.color.to_array()[k]) / 255.0) * texel[k]
                    });
                    let dst = &mut out[y * size.0 + x];
                    for k in 0..4 {
                        dst[k] = src[k] + dst[k] * (1.0 - src[3]);
                    }
                }
            }
        }
    }
}

/// `px` (`size` pixels, as [`fill`] leaves them) as an opaque picture.
pub fn image(px: &[[f32; 4]], size: (usize, usize)) -> image::RgbaImage {
    let byte = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
    image::RgbaImage::from_fn(size.0 as u32, size.1 as u32, |x, y| {
        let p = px[y as usize * size.0 + x as usize];
        image::Rgba([byte(p[0]), byte(p[1]), byte(p[2]), 255])
    })
}
