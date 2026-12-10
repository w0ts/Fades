//! The phone's scaling settles at once and stays: the zoom, the canvas, the
//! shapes and the textures of every frame are the same after the first few,
//! with the window's size handed over the way the system does it (the size
//! in points follows the zoom, one frame late).

use eframe::egui;

use super::Harness;
use super::layout::themed;

/// What a frame left behind that must not change once settled.
#[derive(Debug, PartialEq)]
struct Frame {
    zoom: f32,
    canvas: egui::Vec2,
    shapes: usize,
    textures: usize,
    uploads: usize,
}

/// `frames` frames of an app on a screen of `native` points, a notch's and a
/// home indicator's insets in `insets` (left and right, bottom).
fn run(native: egui::Vec2, insets: (f32, f32), frames: usize) -> Vec<Frame> {
    let mut h: Harness = themed("phone-steady");
    h.app.settings.compact_hub = true;
    let mut zoom = h.ctx.zoom_factor();
    let mut seen = Vec::new();
    for _ in 0..frames {
        let mut audio = vec![0.0; 2 * 512];
        h.renderer.render(&mut audio, 2, None);
        let margin = egui::epaint::MarginF32 {
            left: insets.0 / zoom,
            right: insets.0 / zoom,
            top: 0.0,
            bottom: insets.1 / zoom,
        };
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, native / zoom)),
            safe_area_insets: Some(egui::SafeAreaInsets(margin)),
            ..egui::RawInput::default()
        };
        let app = &mut h.app;
        let mut out = h.ctx.run_ui(input, |ui| app.frame(ui));
        zoom = h.ctx.zoom_factor();
        seen.push(Frame {
            zoom,
            canvas: h.ctx.content_rect().size(),
            shapes: out.shapes.len(),
            textures: h.ctx.tex_manager().read().num_allocated(),
            uploads: out
                .textures_delta
                .set
                .values()
                .flat_map(|v| v.iter())
                .count(),
        });
        out.textures_delta.clear();
    }
    seen
}

/// From the `settled`th frame on, every frame is the same as the last.
fn assert_steady(seen: &[Frame], settled: usize) {
    let last = seen.last().expect("frames");
    for (i, frame) in seen.iter().enumerate().skip(settled) {
        assert_eq!(frame.zoom.to_bits(), last.zoom.to_bits(), "zoom, frame {i}");
        assert_eq!(frame.canvas, last.canvas, "canvas, frame {i}");
        assert_eq!(frame.shapes, last.shapes, "shapes, frame {i}");
        assert_eq!(frame.textures, last.textures, "textures, frame {i}");
        assert_eq!(frame.uploads, 0, "an upload, frame {i}");
    }
}

#[test]
fn a_phone_is_scaled_once_and_then_every_frame_is_the_same() {
    let seen = run(egui::vec2(874.0, 402.0), (62.0, 21.0), 500);
    let zooms: Vec<f32> = seen.iter().map(|f| f.zoom).collect();
    let changes = zooms
        .windows(2)
        .filter(|w| w[0].to_bits() != w[1].to_bits())
        .count();
    assert_eq!(changes, 1, "the zoom changes once: {:?}", &zooms[..6]);
    assert_eq!(
        zooms[3].to_bits(),
        crate::phone::PHONE_ZOOM.to_bits(),
        "{:?}",
        &zooms[..6]
    );
    assert_steady(&seen, 4);
}

#[test]
fn a_tablet_is_never_scaled_and_every_frame_is_the_same() {
    let seen = run(egui::vec2(1180.0, 820.0), (0.0, 20.0), 500);
    assert!(
        seen.iter()
            .all(|f| f.zoom.to_bits() == crate::theme::TOUCH_ZOOM.to_bits())
    );
    assert_steady(&seen, 4);
}
