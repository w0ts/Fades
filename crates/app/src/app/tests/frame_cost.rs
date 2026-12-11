//! What one frame of four playing decks costs the graphics processor on an
//! iPad-sized touch screen: the vertices and indices egui hands to it and
//! the texture bytes it uploads. While stems separate, the model shares
//! the graphics processor with the screen, and every frame's work slows
//! both.

use eframe::egui;
use fades_control::{Action, Trigger};

use super::layout::themed;
use super::{Harness, RATE, write_wav};
use crate::waveform::WaveMode;

/// An iPad held wide, in points, and its pixels per point.
const IPAD: egui::Vec2 = egui::vec2(1180.0, 820.0);
const IPAD_PPP: f32 = 2.0;

/// What a frame gives the graphics processor.
#[derive(Debug, Default, Clone, Copy)]
pub(super) struct Cost {
    pub shapes: usize,
    pub vertices: usize,
    pub indices: usize,
    /// Bytes of texture uploaded.
    pub texture_bytes: usize,
    /// Textures made afresh (a whole image, not a part of one).
    pub new_textures: usize,
}

fn count_shapes(shape: &egui::Shape) -> usize {
    match shape {
        egui::Shape::Vec(shapes) => shapes.iter().map(count_shapes).sum(),
        egui::Shape::Noop => 0,
        _ => 1,
    }
}

fn input(h: &Harness) -> egui::RawInput {
    let mut input = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, h.screen)),
        ..egui::RawInput::default()
    };
    input
        .viewports
        .entry(egui::ViewportId::ROOT)
        .or_default()
        .native_pixels_per_point = Some(IPAD_PPP);
    input
}

/// One frame and its cost.
pub(super) fn costed_frame(h: &mut Harness) -> Cost {
    let mut audio = vec![0.0; 2 * 512];
    h.renderer.render(&mut audio, 2, None);
    let input = input(h);
    let app = &mut h.app;
    let mut output = h.ctx.run_ui(input, |ui| app.frame(ui));
    let shapes = output.shapes.iter().map(|c| count_shapes(&c.shape)).sum();
    let mut cost = Cost {
        shapes,
        ..Cost::default()
    };
    for delta in output.textures_delta.set.values().flatten() {
        let [w, h] = delta.image.size();
        cost.texture_bytes += w * h * delta.image.bytes_per_pixel();
        cost.new_textures += usize::from(delta.pos.is_none());
    }
    output.textures_delta.clear();
    for primitive in h.ctx.tessellate(output.shapes, output.pixels_per_point) {
        if let egui::epaint::Primitive::Mesh(mesh) = primitive.primitive {
            cost.vertices += mesh.vertices.len();
            cost.indices += mesh.indices.len();
        }
    }
    cost
}

/// A track with something in every band all along: a kick on each beat,
/// a held tone and noise, so every column of its waveform draws.
fn music_wav(dir: &std::path::Path, name: &str, bpm: u32, seconds: u32) -> std::path::PathBuf {
    let frames = (RATE * seconds) as usize;
    let beat = f64::from(RATE * 60 / bpm);
    let mut noise = 0x1234_5678_u32;
    let samples: Vec<i16> = (0..frames)
        .flat_map(|i| {
            let t = i as f64 / f64::from(RATE);
            let in_beat = (i as f64 % beat) / beat;
            noise = noise.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            let white = f64::from(noise >> 8) / f64::from(1u32 << 24) * 2.0 - 1.0;
            let kick = (std::f64::consts::TAU * 55.0 * t).sin() * (-8.0 * in_beat).exp();
            let tone = (std::f64::consts::TAU * 660.0 * t).sin() * 0.25;
            let v = 0.5 * kick + tone + 0.15 * white * (0.5 + in_beat);
            let s = (v * 20_000.0) as i16;
            [s, s]
        })
        .collect();
    write_wav(dir, name, &samples)
}

fn kind(shape: &egui::Shape) -> &'static str {
    match shape {
        egui::Shape::LineSegment { .. } => "line segment",
        egui::Shape::Rect(r) if r.corner_radius == egui::CornerRadius::ZERO => "square rect",
        egui::Shape::Rect(_) => "rounded rect",
        egui::Shape::Circle(_) => "circle",
        egui::Shape::Path(_) => "path",
        egui::Shape::Text(_) => "text",
        egui::Shape::Mesh(_) => "mesh",
        _ => "other",
    }
}

fn flatten(clipped: egui::epaint::ClippedShape, out: &mut Vec<egui::epaint::ClippedShape>) {
    match clipped.shape {
        egui::Shape::Vec(shapes) => {
            for shape in shapes {
                flatten(egui::epaint::ClippedShape { shape, ..clipped }, out);
            }
        }
        _ => out.push(clipped),
    }
}

/// One frame's shapes, vertices and indices by kind of shape.
fn breakdown(h: &mut Harness) -> std::collections::BTreeMap<&'static str, (usize, usize, usize)> {
    let mut audio = vec![0.0; 2 * 512];
    h.renderer.render(&mut audio, 2, None);
    let input = input(h);
    let app = &mut h.app;
    let mut output = h.ctx.run_ui(input, |ui| app.frame(ui));
    output.textures_delta.clear();
    let mut flat = Vec::new();
    for clipped in output.shapes {
        flatten(clipped, &mut flat);
    }
    let mut by = std::collections::BTreeMap::new();
    for clipped in flat {
        let entry = by.entry(kind(&clipped.shape)).or_insert((0, 0, 0));
        entry.0 += 1;
        for primitive in h.ctx.tessellate(vec![clipped], output.pixels_per_point) {
            if let egui::epaint::Primitive::Mesh(mesh) = primitive.primitive {
                entry.1 += mesh.vertices.len();
                entry.2 += mesh.indices.len();
            }
        }
    }
    by
}

/// Four decks playing a track on the iPad's touch layout (the
/// compact hub), each waveform in `mode`; `main` shows the four decks
/// stacked, else the mixer screen.
pub(super) fn four_playing(name: &str, mode: WaveMode, main: bool) -> Harness {
    let mut h = themed(name);
    h.screen = IPAD;
    h.app.settings.compact_hub = true;
    h.app.settings.deck_count = 4;
    h.app.settings.wave_mode = mode;
    h.app.settings.overview_wave_mode = mode;
    h.app.settings.hub_main = main;
    h.app.settings.main_four = main;
    let files: Vec<_> = (0..4)
        .map(|d| music_wav(&h.dir, &format!("music{d}"), 120 + 4 * d as u32, 40))
        .collect();
    let ids = h.app.browser.add_files(&files);
    for (deck, id) in ids.iter().enumerate() {
        h.app.load_from_library(deck, *id);
    }
    h.until("the four decks load", |a| {
        a.decks[..4]
            .iter()
            .all(|d| d.plain_audio().is_some() && !d.is_busy())
    });
    h.until_engine("the engine has them", |s| {
        s.decks[..4].iter().all(|d| d.loaded)
    });
    for deck in 0..4 {
        let state = h.app.engine_state();
        h.app
            .execute(Action::PlayPause { deck }, Trigger::Press, &state);
        h.app.flush();
    }
    h.until_engine("they play", |s| s.decks[..4].iter().all(|d| d.playing));
    // Fonts, covers and the first textures settle.
    for _ in 0..10 {
        costed_frame(&mut h);
    }
    h
}

/// The highest cost of `frames` frames.
pub(super) fn worst(h: &mut Harness, frames: usize) -> Cost {
    (0..frames).fold(Cost::default(), |worst, _| {
        let c = costed_frame(h);
        Cost {
            shapes: worst.shapes.max(c.shapes),
            vertices: worst.vertices.max(c.vertices),
            indices: worst.indices.max(c.indices),
            texture_bytes: worst.texture_bytes.max(c.texture_bytes),
            new_textures: worst.new_textures.max(c.new_textures),
        }
    })
}

#[test]
#[ignore = "a measure: run with --ignored --nocapture"]
fn the_cost_of_a_frame_of_four_playing_decks_on_an_ipad() {
    for main in [false, true] {
        for mode in [WaveMode::Spectrum, WaveMode::ThreeBand, WaveMode::Stems] {
            let mut h = four_playing("frame cost", mode, main);
            let c = worst(&mut h, 20);
            let screen = if main { "four decks" } else { "mixer" };
            println!("{screen} {mode:?}: {c:?}");
            for (kind, (n, v, i)) in breakdown(&mut h) {
                println!("    {kind}: {n} shapes, {v} vertices, {i} indices");
            }
        }
    }
}

/// One frame: the delay it asks for the next and why.
fn paced_frame(h: &mut Harness) -> (std::time::Duration, Vec<String>) {
    let mut audio = vec![0.0; 2 * 512];
    h.renderer.render(&mut audio, 2, None);
    let input = input(h);
    let app = &mut h.app;
    let mut output = h.ctx.run_ui(input, |ui| app.frame(ui));
    output.textures_delta.clear();
    let delay = output.viewport_output[&egui::ViewportId::ROOT].repaint_delay;
    let causes = h
        .ctx
        .repaint_causes()
        .iter()
        .map(ToString::to_string)
        .collect();
    (delay, causes)
}

#[test]
#[ignore = "a measure: run with --ignored --nocapture"]
fn the_pace_of_four_playing_decks_while_they_separate() {
    for main in [false, true] {
        let mut h = four_playing("frame pace", WaveMode::Spectrum, main);
        h.app.browser.stem_jobs().hold.set(true);
        let ctx = h.ctx.clone();
        for deck in 0..4 {
            h.app.start_live_stems(deck, &ctx);
        }
        assert!(h.app.browser.stem_jobs().live_running());
        let mut delays = std::collections::BTreeMap::new();
        let mut causes = std::collections::BTreeMap::new();
        let start = std::time::Instant::now();
        let mut frames = 0;
        while start.elapsed() < std::time::Duration::from_secs(3) {
            let began = std::time::Instant::now();
            let (delay, why) = paced_frame(&mut h);
            frames += 1;
            *delays.entry(delay.as_millis()).or_insert(0) += 1;
            if delay < crate::repaint::SEPARATING_FRAME {
                for c in why {
                    *causes.entry(c).or_insert(0) += 1;
                }
            }
            let wait = delay.max(std::time::Duration::from_secs_f64(1.0 / 60.0));
            std::thread::sleep(wait.saturating_sub(began.elapsed()));
        }
        println!("main {main}: {frames} frames in 3 s; delays (ms: frames) {delays:?}");
        for (c, n) in causes {
            println!("    {n} x {c}");
        }
        for deck in 0..4 {
            h.app.browser.stem_jobs().stop_live(deck);
        }
        h.app.browser.stem_jobs().hold.set(false);
    }
}

/// Vertices a frame of four playing decks on an iPad may hand the
/// graphics processor, with the waveforms drawn as columns (three bands):
/// measured 87.5 thousand (and 143.5 thousand indices) once the columns
/// became one mesh of rectangles; 169 thousand (633 thousand indices) as
/// line segments.
const FOUR_DECKS_VERTICES: usize = 96_000;
const FOUR_DECKS_INDICES: usize = 160_000;
/// Texture bytes a frame uploads with the waveforms drawn as density
/// pictures: one picture a zoomed waveform, 32 rows of a pixel a column
/// (measured 1.08 MB for the four).
const FOUR_DECKS_TEXTURE_BYTES: usize = 1_200_000;

#[test]
fn a_frame_of_four_playing_decks_on_an_ipad_stays_light() {
    let mut h = four_playing("frame cost bands", WaveMode::ThreeBand, true);
    let bands = worst(&mut h, 5);
    assert!(
        bands.vertices <= FOUR_DECKS_VERTICES && bands.indices <= FOUR_DECKS_INDICES,
        "{bands:?}"
    );
    drop(h);
    let mut h = four_playing("frame cost density", WaveMode::Spectrum, true);
    let density = worst(&mut h, 5);
    assert!(
        density.texture_bytes > 0,
        "the zoomed waveforms scroll: {density:?}"
    );
    assert!(
        density.texture_bytes <= FOUR_DECKS_TEXTURE_BYTES,
        "{density:?}"
    );
    assert_eq!(
        density.new_textures, 0,
        "the same textures, refilled: {density:?}"
    );
}
