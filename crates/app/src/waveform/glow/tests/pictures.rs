//! Pictures of the single-colour look, drawn by the waveform's own painter
//! and egui's own tessellator, filled offline into a PNG (no window,
//! `crate::test_pictures`).

use eframe::egui::{self, Color32};
use fades_decode::Track;

use crate::waveform::{self, Peaks, WaveLook, WaveMode, WavePalette, WaveStyle};

/// A deck's waveform in points, and the screen's pixels per point.
const SIZE: (f32, f32) = (560.0, 60.0);
const PPP: f32 = 2.0;
/// The seconds shown, the playhead in the middle.
const SPAN_S: f64 = 12.0;

/// `lanes` one under the other (each its peaks and its style), as a deck
/// draws its waveforms, `window` seconds of them.
fn picture(lanes: &[(Peaks, WaveStyle)], window: (f64, f64)) -> image::RgbaImage {
    let t = crate::theme::DARK;
    let ctx = egui::Context::default();
    ctx.set_pixels_per_point(PPP);
    let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(SIZE.0, SIZE.1));
    let raw = egui::RawInput {
        screen_rect: Some(screen),
        ..Default::default()
    };
    let position_s = window.0.midpoint(window.1);
    let mut frame = |ctx: &egui::Context| {
        let painter = ctx.layer_painter(egui::LayerId::background());
        painter.rect_filled(screen, 0.0, t.base);
        let gap = 1.0;
        let lane = (SIZE.1 - gap * (lanes.len() - 1) as f32) / lanes.len() as f32;
        for (n, (peaks, style)) in lanes.iter().enumerate() {
            let top = n as f32 * (lane + gap);
            let rect = egui::Rect::from_min_size(egui::pos2(0.0, top), egui::vec2(SIZE.0, lane));
            let painter = painter.with_clip_rect(rect);
            painter.rect_filled(rect, 2.0, t.well);
            waveform::paint(&painter, rect, peaks, window, position_s, style);
            let x = waveform::x_of(rect, window, position_s);
            waveform::marker(&painter, rect, x, t.danger, 1.5);
        }
    };
    // Two passes, so the context has its fonts (the tessellator needs them).
    ctx.run_pass(raw.clone(), &mut frame).textures_delta.clear();
    let mut output = ctx.run_pass(raw, &mut frame);
    output.textures_delta.clear();
    let ppp = output.pixels_per_point;
    let prims = ctx.tessellate(output.shapes, ppp);
    let size = ((SIZE.0 * ppp) as usize, (SIZE.1 * ppp) as usize);
    let mut px = vec![[0.0f32; 4]; size.0 * size.1];
    let untextured = crate::test_pictures::Textures::default();
    crate::test_pictures::fill(&mut px, size, &prims, (ppp, &untextured));
    crate::test_pictures::image(&px, size)
}

fn mono(colour: Color32) -> WaveStyle {
    WaveStyle {
        mode: WaveMode::Mono,
        colors: [colour; 3],
        direct: false,
    }
}

/// The `SPAN_S` seconds, of a track `duration_s` long, where its quietest
/// lane is loudest: every stem plays there.
fn busiest(lanes: &[(Peaks, WaveStyle)], duration_s: f64) -> (f64, f64) {
    let starts = (0..).map(|n| f64::from(n) * SPAN_S / 2.0);
    starts
        .take_while(|from| from + SPAN_S <= duration_s)
        .map(|from| {
            let quietest = lanes
                .iter()
                .map(|(p, _)| p.amplitude(from, from + SPAN_S))
                .fold(f32::MAX, f32::min);
            (quietest, from)
        })
        .max_by(|a, b| a.0.total_cmp(&b.0))
        .map_or((0.0, SPAN_S), |(_, from)| (from, from + SPAN_S))
}

/// The four stems' sum.
fn mix(stems: &[Track]) -> Track {
    let rate = stems[0].sample_rate();
    let len = stems.iter().map(|s| s.samples().len()).min().unwrap_or(0);
    let samples = (0..len)
        .map(|i| stems.iter().map(|s| s.samples()[i]).sum())
        .collect();
    Track::from_stereo(rate, samples)
}

#[test]
#[ignore = "writes pictures; set FADES_STEMWAVE_OUT=<dir> and FADES_STEMWAVE_STEMS=<stem file copy>"]
fn pictures_of_the_single_colour_look() {
    let (Some(dir), Some(stems)) = (
        fades_formats::env::var_os("FADES_STEMWAVE_OUT"),
        fades_formats::env::var_os("FADES_STEMWAVE_STEMS"),
    ) else {
        return;
    };
    let dir = std::path::PathBuf::from(dir);
    let stems = crate::stems::decode(std::path::Path::new(&stems), &fades_decode::Silent)
        .expect("the stem file decodes");
    let colours = fades_encode::generated_stems();
    let lanes: Vec<(Peaks, WaveStyle)> = crate::stems::display_order()
        .iter()
        .map(|&stem| {
            let [r, g, b] = colours[stem].rgb().expect("a stem colour");
            let colour = Color32::from_rgb(r, g, b);
            (Peaks::compute(&stems.0[stem]), mono(colour))
        })
        .collect();
    let track = &stems.0[0];
    let duration_s = track.frames() as f64 / f64::from(track.sample_rate());
    let window = busiest(&lanes, duration_s);
    picture(&lanes, window)
        .save(dir.join("d-real.png"))
        .expect("the picture saves");
    let look = WaveLook {
        mode: WaveMode::Mono,
        palette: WavePalette::default(),
    };
    let style = look.style(&crate::theme::DARK, [[0; 3]; 3]);
    let whole = [(Peaks::compute(&mix(&stems.0)), style)];
    picture(&whole, window)
        .save(dir.join("d-mono.png"))
        .expect("the picture saves");
}
