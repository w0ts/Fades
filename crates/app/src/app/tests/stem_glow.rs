//! A deck's stem lanes in the single-colour look: each column light along
//! its centre line, fading to a darker shade of the stem's colour at its
//! peaks (`waveform::glow`).

use std::sync::Arc;

use eframe::egui::{Color32, Rect, Shape, epaint::ClippedShape};
use fades_engine::{STEMS, StemBlock};

use super::cues::frame_with;
use super::{Harness, click_wav};

/// The colours of the mesh vertices painted inside `rect`.
fn colours_in(shapes: &[ClippedShape], rect: Rect) -> Vec<Color32> {
    fn walk(shape: &Shape, rect: Rect, out: &mut Vec<Color32>) {
        match shape {
            Shape::Vec(shapes) => shapes.iter().for_each(|s| walk(s, rect, out)),
            Shape::Mesh(mesh) => out.extend(
                mesh.vertices
                    .iter()
                    .filter(|v| rect.contains(v.pos))
                    .map(|v| v.color),
            ),
            _ => {}
        }
    }
    let mut out = Vec::new();
    for s in shapes {
        walk(&s.shape, rect, &mut out);
    }
    out
}

fn brightness(c: Color32) -> u32 {
    let [r, g, b, _] = c.to_array();
    u32::from(r) + u32::from(g) + u32::from(b)
}

#[test]
fn a_decks_stem_lanes_glow_along_their_centre_line() {
    let mut h = Harness::new("stem-lanes-glow");
    h.big_view_in_decks();
    h.app.settings.auto_analyze_on_load = false;
    let file = click_wav(&h.dir, "plain", 120, 6);
    let ids = h.app.browser.add_files(std::slice::from_ref(&file));
    h.app.load_from_library(0, ids[0]);
    h.until("deck A loads", |app| {
        app.decks[0].track_id() == Some(ids[0]) && !app.decks[0].is_busy()
    });
    h.until_engine("the engine has the track", |s| s.decks[0].loaded);
    let deck = &mut h.app.decks[0];
    deck.set_parts(
        deck.parts()
            .with_big_view(crate::deck_view::BigView::StemLanes),
    );
    let ctx = h.ctx.clone();
    h.app.start_live_stems(0, &ctx);
    h.until("the job ends without a model", |app| {
        app.browser.stem_jobs().live_growing(0).is_none()
    });
    let growing = Arc::clone(h.app.decks[0].growing().expect("stems to come"));
    for b in 0..growing.blocks() {
        let samples = 2 * growing.block_frames(b).len();
        // A tone that swells, so the lanes have loud and quiet parts.
        let block = StemBlock::new(std::array::from_fn::<_, STEMS, _>(|stem| {
            (0..samples)
                .map(|i| {
                    let t = (i / 2) as f32;
                    let swell = 0.2 + 0.6 * (t * 0.0005).sin().abs();
                    swell * (t * 0.05 * (stem + 1) as f32).sin()
                })
                .collect::<Vec<f32>>()
                .into_boxed_slice()
        }));
        assert!(growing.publish(b, Arc::new(block)));
    }
    h.frame();
    let shapes = frame_with(&mut h, Vec::new());
    let lanes: Vec<Rect> = h.app.decks[0].lanes_drawn.iter().map(|l| l.0).collect();
    assert_eq!(lanes.len(), STEMS, "four lanes");
    for (stem, rect) in lanes.into_iter().enumerate() {
        // Its centre strip, against the whole lane.
        let colours = colours_in(&shapes, rect);
        let centre = colours_in(
            &shapes,
            rect.shrink2(eframe::egui::vec2(0.0, rect.height() * 0.45)),
        );
        let brightest_centre = centre.iter().copied().map(brightness).max();
        let darkest = colours.iter().copied().map(brightness).min();
        assert!(
            brightest_centre > darkest,
            "lane {stem}: lighter at the centre line ({brightest_centre:?}) than at the peaks ({darkest:?})"
        );
        let distinct: std::collections::HashSet<_> = colours.iter().collect();
        assert!(
            distinct.len() > 8,
            "lane {stem}: more than one flat colour ({})",
            distinct.len()
        );
    }
}
