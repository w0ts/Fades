//! The two spectrogram modes of the zoomed waveforms (the decks' close-ups,
//! the strips above the decks, the Track Editor's big waveform), drawn from
//! the track's spectrogram ([`fades_analysis::spectrogram`]):
//!
//! - Spectrogram: the waveform's outline, each column a textured strip
//!   whose texture holds that column's bands, bass at the centre line and
//!   highs at the edges, as bright as they are loud.
//! - Full spectrogram: one image over the whole view, time across and
//!   frequency up, the colour the level.
//!
//! Either way the texture is a screen pixel per column and a texel per
//! band, made again only when what shows changes. Its columns always cover
//! the same stretch of the track (whole multiples of a pixel's seconds), so
//! scrolling moves them by whole pixels instead of cutting them afresh.

mod colours;
mod job;
#[cfg(test)]
mod pictures;

use eframe::egui::{
    self, Color32, ColorImage, Mesh, Painter, Rect, TextureHandle, TextureId, TextureOptions,
    epaint::Vertex, pos2, vec2,
};
use fades_analysis::spectrogram::{BANDS, Column, Spectrogram};

pub use colours::{band_hues, ramp, shade};
pub use job::SpectroJob;

use super::{Fine, Peaks, WaveMode, WaveStyle};

/// What a spectrogram view draws from.
#[derive(Clone, Copy)]
pub struct Sources<'a> {
    /// The waveform, for the outline.
    pub peaks: &'a Peaks,
    /// The outline zoomed in past the waveform's bins (the decoded audio).
    pub fine: Option<&'a dyn Fine>,
    pub spectrogram: &'a Spectrogram,
}

impl std::fmt::Debug for Sources<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Sources")
            .field("fine", &self.fine.is_some())
            .finish_non_exhaustive()
    }
}

/// The screen pixels a view draws, one column each: column `i` covers the
/// seconds `(first + i) * step` to the next, from `x0 + i * width`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Pixels {
    pub first: i64,
    pub count: usize,
    /// Seconds per column.
    pub step: f64,
    pub x0: f32,
    /// Points per column (one screen pixel).
    pub width: f32,
}

impl Pixels {
    /// The pixels of `window` in `rect` at `pixels_per_point`; `None` when
    /// there is nothing to draw.
    pub fn of(rect: Rect, (from_s, to_s): (f64, f64), pixels_per_point: f32) -> Option<Self> {
        let ppp = pixels_per_point.max(0.5);
        let count = (rect.width() * ppp).round();
        if count < 1.0 {
            return None;
        }
        let step = (to_s - from_s) / f64::from(count);
        if !(step > 0.0 && step.is_finite() && from_s.is_finite()) {
            return None;
        }
        Some(Self {
            first: (from_s / step).round() as i64,
            count: count as usize,
            step,
            x0: rect.left(),
            width: 1.0 / ppp,
        })
    }

    /// The seconds column `i` covers.
    pub fn seconds(&self, i: usize) -> (f64, f64) {
        let t0 = (self.first + i as i64) as f64 * self.step;
        (t0, t0 + self.step)
    }

    pub fn x(&self, i: usize) -> f32 {
        self.x0 + i as f32 * self.width
    }
}

/// Each column's bands; `None` outside the track.
fn columns(spectrogram: &Spectrogram, pixels: &Pixels) -> impl Iterator<Item = Option<Column>> {
    (0..pixels.count).map(|i| {
        let (t0, t1) = pixels.seconds(i);
        spectrogram.bands(t0, t1)
    })
}

/// The Spectrogram mode's texture: a column per pixel, a row per band
/// (bass in the first), each band in its hue (`hues`) as bright as it is
/// loud.
pub fn outline_image(
    spectrogram: &Spectrogram,
    pixels: &Pixels,
    hues: &[Color32; BANDS],
) -> ColorImage {
    let width = pixels.count;
    let mut image = vec![Color32::TRANSPARENT; width * BANDS];
    for (x, column) in columns(spectrogram, pixels).enumerate() {
        let Some(column) = column else { continue };
        for (band, (&level, &hue)) in column.iter().zip(hues).enumerate() {
            image[band * width + x] = shade(hue, level);
        }
    }
    ColorImage::new([width, BANDS], image)
}

/// The Full spectrogram's image: a column per pixel, a row per band (the
/// highest at the top), each band in `ramp`'s colour for its level.
pub fn full_image(spectrogram: &Spectrogram, pixels: &Pixels, ramp: &[Color32; 256]) -> ColorImage {
    let width = pixels.count;
    let mut image = vec![Color32::TRANSPARENT; width * BANDS];
    for (x, column) in columns(spectrogram, pixels).enumerate() {
        let Some(column) = column else { continue };
        for (band, &level) in column.iter().enumerate() {
            image[(BANDS - 1 - band) * width + x] = ramp[usize::from(level)];
        }
    }
    ColorImage::new([width, BANDS], image)
}

/// The outline of the seconds `t0..t1` (lowest and highest sample): the
/// finer source's where the span is shorter than a bin. `None` before the
/// track.
fn outline(sources: &Sources<'_>, t0: f64, t1: f64) -> Option<(f32, f32)> {
    if t1 <= 0.0 {
        return None;
    }
    let fine = sources
        .fine
        .filter(|_| t1 - t0 < sources.peaks.bin_s)
        .and_then(|fine| fine.outline(t0, t1));
    Some(fine.unwrap_or_else(|| sources.peaks.range(t0, t1)))
}

/// A strip `x` wide from the centre line `centre_y` (the texture's first
/// row, bass) out to `edge_y` (its last, highs), sampling texture column
/// `u`.
fn strip(mesh: &mut Mesh, (x0, x1): (f32, f32), (centre_y, edge_y): (f32, f32), u: f32) {
    let base = mesh.vertices.len() as u32;
    for (x, y, v) in [
        (x0, centre_y, 0.0),
        (x1, centre_y, 0.0),
        (x1, edge_y, 1.0),
        (x0, edge_y, 1.0),
    ] {
        mesh.vertices.push(Vertex {
            pos: pos2(x, y),
            uv: pos2(u, v),
            color: Color32::WHITE,
        });
    }
    mesh.indices
        .extend_from_slice(&[base, base + 1, base + 2, base, base + 2, base + 3]);
}

/// The Spectrogram mode's mesh: for each column, a strip up to its highest
/// sample and one down to its lowest, both from the centre line, over the
/// column's bands in `texture`.
pub fn outline_mesh(
    texture: TextureId,
    rect: Rect,
    pixels: &Pixels,
    outline: impl Fn(f64, f64) -> Option<(f32, f32)>,
) -> Mesh {
    let mid = rect.center().y;
    let half = rect.height() * 0.48;
    let mut mesh = Mesh::with_texture(texture);
    mesh.reserve_triangles(pixels.count * 4);
    mesh.reserve_vertices(pixels.count * 8);
    for i in 0..pixels.count {
        let (t0, t1) = pixels.seconds(i);
        let Some((lo, hi)) = outline(t0, t1) else {
            continue;
        };
        let (top, bottom) = (hi.clamp(0.0, 1.0), lo.clamp(-1.0, 0.0));
        if top - bottom < 0.002 {
            continue;
        }
        let u = (i as f32 + 0.5) / pixels.count as f32;
        let x = (pixels.x(i), pixels.x(i) + pixels.width);
        strip(&mut mesh, x, (mid, mid - top * half), u);
        strip(&mut mesh, x, (mid, mid - bottom * half), u);
    }
    mesh
}

/// What a view's texture shows: it is made again when this changes.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Key {
    spectrogram: usize,
    columns: usize,
    pixels: (i64, usize, f64),
    mode: WaveMode,
    colors: [Color32; 3],
}

#[derive(Clone)]
struct Kept {
    key: Key,
    texture: TextureHandle,
}

/// The view `id`'s texture for `key`: the one kept when it shows that,
/// else `image` uploaded into it.
fn texture(
    ctx: &egui::Context,
    id: egui::Id,
    key: Key,
    image: impl FnOnce() -> ColorImage,
) -> TextureHandle {
    let kept = ctx.data(|d| d.get_temp::<Kept>(id));
    if let Some(kept) = &kept
        && kept.key == key
    {
        return kept.texture.clone();
    }
    let image = image();
    let texture = match kept {
        Some(mut kept) => {
            kept.texture.set(image, TextureOptions::LINEAR);
            kept.texture
        }
        None => ctx.load_texture("spectrogram", image, TextureOptions::LINEAR),
    };
    ctx.data_mut(|d| {
        d.insert_temp(
            id,
            Kept {
                key,
                texture: texture.clone(),
            },
        );
    });
    texture
}

/// The view `id` has a texture kept: it drew from the spectrogram.
#[cfg(test)]
pub fn drawn(ctx: &egui::Context, id: egui::Id) -> bool {
    ctx.data(|d| d.get_temp::<Kept>(id)).is_some()
}

/// Draws `window` of the track in `rect` in `style`'s spectrogram mode,
/// dimmed where it is played (before `position_s`); `false` (nothing
/// drawn) in the other modes. `id` is the view's own: it keeps the view's
/// texture.
pub fn paint(
    painter: &Painter,
    rect: Rect,
    sources: Sources<'_>,
    (window, position_s): ((f64, f64), f64),
    style: &WaveStyle,
    id: egui::Id,
) -> bool {
    if !style.mode.is_spectrogram() {
        return false;
    }
    let ctx = painter.ctx();
    let Some(pixels) = Pixels::of(rect, window, ctx.pixels_per_point()) else {
        return true;
    };
    let spectrogram = sources.spectrogram;
    let key = Key {
        spectrogram: std::ptr::from_ref(spectrogram) as usize,
        columns: spectrogram.levels().first().map_or(0, Vec::len),
        pixels: (pixels.first, pixels.count, pixels.step),
        mode: style.mode,
        colors: style.colors,
    };
    let full = style.mode == WaveMode::FullSpectrogram;
    let texture = texture(ctx, id, key, || {
        if full {
            full_image(spectrogram, &pixels, &ramp(style.colors))
        } else {
            outline_image(spectrogram, &pixels, &band_hues(style.colors))
        }
    });
    if full {
        let shown = Rect::from_min_size(
            pos2(pixels.x0, rect.top()),
            vec2(pixels.count as f32 * pixels.width, rect.height()),
        );
        let uv = Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
        painter.image(texture.id(), shown, uv, Color32::WHITE);
    } else {
        let mesh = outline_mesh(texture.id(), rect, &pixels, |t0, t1| {
            outline(&sources, t0, t1)
        });
        painter.add(egui::Shape::mesh(mesh));
    }
    super::dim_played(painter, rect, window, position_s);
    true
}

#[cfg(test)]
mod tests {
    use std::f32::consts::TAU;
    use std::sync::atomic::AtomicBool;

    use fades_decode::Track;

    use super::*;
    use crate::waveform::FRAMES_PER_BIN;

    pub(super) fn tone_track(hz: f32, seconds: f32) -> Track {
        let rate = 44_100;
        let n = (rate as f32 * seconds) as usize;
        let samples = (0..n)
            .flat_map(|i| {
                let s = 0.5 * (TAU * hz * i as f32 / rate as f32).sin();
                [s, s]
            })
            .collect();
        Track::from_stereo(rate, samples)
    }

    pub(super) fn spectrogram_of(track: &Track) -> Spectrogram {
        Spectrogram::compute(
            track.samples(),
            track.sample_rate(),
            FRAMES_PER_BIN,
            1,
            &AtomicBool::new(false),
        )
        .unwrap()
    }

    fn rect(width: f32) -> Rect {
        Rect::from_min_size(pos2(10.0, 0.0), vec2(width, 100.0))
    }

    #[test]
    fn a_pixel_s_column_keeps_its_stretch_while_the_track_scrolls() {
        let a = Pixels::of(rect(200.0), (1.0, 3.0), 2.0).unwrap();
        assert_eq!(a.count, 400);
        assert!((a.width - 0.5).abs() < 1e-6);
        // A fifth of a pixel later: the same columns.
        let b = Pixels::of(rect(200.0), (1.0 + a.step * 0.2, 3.0 + a.step * 0.2), 2.0).unwrap();
        assert_eq!(a.first, b.first);
        assert_eq!(a.seconds(7), b.seconds(7));
        // Most of a pixel later: one column on, the same stretches.
        let c = Pixels::of(rect(200.0), (1.0 + a.step * 0.8, 3.0 + a.step * 0.8), 2.0).unwrap();
        assert_eq!(c.first, a.first + 1);
        assert!((c.seconds(0).0 - a.seconds(1).0).abs() < 1e-12);
        assert!(Pixels::of(rect(0.2), (1.0, 3.0), 1.0).is_none());
        assert!(Pixels::of(rect(200.0), (3.0, 3.0), 1.0).is_none());
    }

    #[test]
    fn the_full_image_has_the_highs_on_top_and_nothing_outside_the_track() {
        let track = tone_track(9_000.0, 2.0);
        let s = spectrogram_of(&track);
        let pixels = Pixels::of(rect(100.0), (-1.0, 3.0), 1.0).unwrap();
        let ramp = ramp([Color32::RED, Color32::GREEN, Color32::WHITE]);
        let image = full_image(&s, &pixels, &ramp);
        assert_eq!(image.size, [100, BANDS]);
        let at = |x: usize, band: usize| image.pixels[(BANDS - 1 - band) * 100 + x];
        let band = fades_analysis::spectrogram::band_of(9_000.0).unwrap();
        assert!(at(50, band).a() == 255, "the tone");
        assert_eq!(at(50, 2).a(), 0, "no bass");
        assert_eq!(at(10, band).a(), 0, "before the track");
        assert_eq!(at(90, band).a(), 0, "after it");
    }

    #[test]
    fn the_outline_image_puts_the_bass_in_the_first_row() {
        let track = tone_track(80.0, 2.0);
        let s = spectrogram_of(&track);
        let pixels = Pixels::of(rect(50.0), (0.5, 1.5), 1.0).unwrap();
        let hues = [Color32::from_rgb(0, 200, 0); BANDS];
        let image = outline_image(&s, &pixels, &hues);
        let band = fades_analysis::spectrogram::band_of(80.0).unwrap();
        let loud = image.pixels[band * 50 + 25];
        let quiet = image.pixels[(BANDS - 1) * 50 + 25];
        assert!(loud.g() > 150 && quiet.g() < 70, "{loud:?} vs {quiet:?}");
    }

    #[test]
    fn the_outline_mesh_spans_each_column_s_highest_and_lowest_sample() {
        let pixels = Pixels::of(rect(4.0), (0.0, 4.0), 1.0).unwrap();
        let mesh = outline_mesh(TextureId::default(), rect(4.0), &pixels, |t0, _| {
            (t0 < 3.0).then_some((-0.5, 1.0))
        });
        // Three columns, two strips each; the fourth is outside.
        assert_eq!(mesh.vertices.len(), 3 * 8);
        let ys: Vec<f32> = mesh.vertices.iter().map(|v| v.pos.y).collect();
        let (top, bottom) = ys
            .iter()
            .fold((f32::MAX, f32::MIN), |(a, b), &y| (a.min(y), b.max(y)));
        assert!((top - (50.0 - 48.0)).abs() < 1e-3, "{top}");
        assert!((bottom - (50.0 + 24.0)).abs() < 1e-3, "{bottom}");
        // The centre line samples the bass (v = 0), the edges the highs.
        for v in &mesh.vertices {
            let at_centre = (v.pos.y - 50.0).abs() < 1e-3;
            assert_eq!(v.uv.y, if at_centre { 0.0 } else { 1.0 });
        }
    }
}
