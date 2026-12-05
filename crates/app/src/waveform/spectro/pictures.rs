//! Pictures of the two spectrogram modes from a synthetic track, drawn on
//! the processor the way the view's texture and mesh draw them (no window):
//! `FADES_SPECTRO_PICTURES=<folder> cargo test -p fades-app --lib
//! spectro::pictures -- --ignored`.

use std::f32::consts::TAU;
use std::path::Path;

use eframe::egui::{Color32, Rect, pos2, vec2};
use fades_analysis::spectrogram::BANDS;
use fades_decode::Track;

use super::{Pixels, band_hues, full_image, ramp, shade};
use crate::waveform::{Peaks, WavePalette};

const RATE: u32 = 44_100;

/// 16 seconds at 124 BPM: kicks on the beats, hats between them, a bass
/// line, and from 8 s a sung-like line (a tone and its harmonics, with
/// vibrato); a breakdown without kicks from 12 s.
fn synthetic_track() -> Track {
    let n = 16 * RATE as usize;
    let beat = 60.0 / 124.0;
    let step = TAU / RATE as f32;
    let mut noise = 1u32;
    // Each sound's phase (radians), moved on by its frequency per sample.
    let (mut kick_at, mut bass_at, mut voice_at) = (0.0f32, 0.0f32, 0.0f32);
    let mut samples = Vec::with_capacity(2 * n);
    for i in 0..n {
        let t = i as f32 / RATE as f32;
        let in_beat = t % beat;
        if in_beat < 1.0 / RATE as f32 {
            kick_at = 0.0;
        }
        kick_at += step * (45.0 + 90.0 * (-in_beat * 35.0).exp());
        let kick = if t < 12.0 {
            0.8 * kick_at.sin() * (-in_beat * 14.0).exp()
        } else {
            0.0
        };
        noise = noise.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        let white = (noise >> 8) as f32 / (1u32 << 24) as f32 - 0.5;
        let off = (t + beat / 2.0) % beat;
        let hat = 0.35 * white * (-off * 60.0).exp();
        bass_at += step * [55.0, 55.0, 73.4, 65.4][((t / (2.0 * beat)) as usize) % 4];
        let bass = 0.3 * bass_at.sin();
        voice_at += step * 330.0 * (1.0 + 0.01 * (TAU * 5.5 * t).sin());
        let voice = if t >= 8.0 {
            (1..6)
                .map(|h| 0.12 / h as f32 * (voice_at * h as f32).sin())
                .sum::<f32>()
        } else {
            0.0
        };
        let s = (kick + hat + bass + voice).clamp(-1.0, 1.0);
        samples.extend([s, s]);
    }
    Track::from_stereo(RATE, samples)
}

/// `colour` (premultiplied) over `under`.
fn over(colour: Color32, under: Color32) -> [u8; 4] {
    let a = f32::from(colour.a()) / 255.0;
    let blend = |c: u8, u: u8| (f32::from(c) + f32::from(u) * (1.0 - a)).round().min(255.0) as u8;
    [
        blend(colour.r(), under.r()),
        blend(colour.g(), under.g()),
        blend(colour.b(), under.b()),
        255,
    ]
}

fn save(path: &Path, (width, height): (usize, usize), pixels: Vec<u8>) {
    image::RgbaImage::from_raw(width as u32, height as u32, pixels)
        .expect("a pixel per place")
        .save(path)
        .expect("written");
}

#[test]
#[ignore = "writes pictures, run on purpose"]
fn pictures_of_the_spectrogram_modes() {
    let Some(folder) = std::env::var_os("FADES_SPECTRO_PICTURES") else {
        return;
    };
    let folder = Path::new(&folder);
    std::fs::create_dir_all(folder).expect("folder");
    let track = synthetic_track();
    let peaks = Peaks::compute(&track);
    let spectrogram = super::tests::spectrogram_of(&track);
    let theme = crate::theme::DARK;
    let colors = WavePalette::default().colors(&theme, [[0; 3]; 3]);
    let (width, height) = (1600usize, 200usize);
    let rect = Rect::from_min_size(pos2(0.0, 0.0), vec2(width as f32, height as f32));
    let pixels = Pixels::of(rect, (0.0, 16.0), 1.0).expect("columns");

    // Spectrogram: each column's outline, its bands from the centre out.
    let hues = band_hues(colors);
    let mid = height as f32 / 2.0;
    let half = height as f32 * 0.48;
    let mut picture = Vec::with_capacity(width * height * 4);
    for y in 0..height {
        for x in 0..width {
            let (t0, t1) = pixels.seconds(x);
            let (lo, hi) = peaks.range(t0, t1);
            let off = mid - (y as f32 + 0.5);
            let reach = if off >= 0.0 {
                hi.max(0.0)
            } else {
                -lo.min(0.0)
            } * half;
            let colour = match spectrogram.bands(t0, t1) {
                Some(column) if off.abs() < reach => {
                    let band = ((off.abs() / reach) * BANDS as f32) as usize;
                    shade(hues[band.min(BANDS - 1)], column[band.min(BANDS - 1)])
                }
                _ => Color32::TRANSPARENT,
            };
            picture.extend(over(colour, theme.well));
        }
    }
    save(&folder.join("spectrogram.png"), (width, height), picture);

    // Full spectrogram: the image stretched over the view's height.
    let image = full_image(&spectrogram, &pixels, &ramp(colors));
    let mut picture = Vec::with_capacity(width * height * 4);
    for y in 0..height {
        let row = (y * BANDS / height).min(BANDS - 1);
        for x in 0..width {
            picture.extend(over(image.pixels[row * width + x], theme.well));
        }
    }
    save(
        &folder.join("full-spectrogram.png"),
        (width, height),
        picture,
    );
}
