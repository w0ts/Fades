//! The loop on the waveforms: a playing loop tints its seconds and
//! brackets its ends over the zoomed waveform and over the overview.

use eframe::egui::{Pos2, Rect, Shape, epaint::ClippedShape};
use fades_engine::{Command, DeckCommand};

use super::Harness;
use super::cues::{frame_with, loaded};
use crate::waveform::loop_look;

/// The loop's fills and the points of its brackets, as painted.
fn loop_shapes(shapes: &[ClippedShape]) -> (Vec<Rect>, Vec<Vec<Pos2>>) {
    let look = loop_look(true);
    let mut fills = Vec::new();
    let mut ends = Vec::new();
    for s in shapes {
        match &s.shape {
            Shape::Rect(r) if r.fill == look.fill => fills.push(r.rect),
            Shape::Path(p) if (p.stroke.width - look.edge.width).abs() < 1e-6 => {
                ends.push(p.points.clone());
            }
            _ => {}
        }
    }
    (fills, ends)
}

#[test]
fn a_playing_loop_shows_on_the_zoomed_waveform_and_the_overview() {
    let mut h = Harness::new("loop-marks");
    h.big_view_in_decks();
    loaded(&mut h);
    h.app
        .outbox
        .push(Command::Deck(0, DeckCommand::AutoLoop { beats: 4.0 }));
    h.app.flush();
    h.until_engine("the loop is on", |s| s.decks[0].loop_active);
    h.frame();
    let shapes = frame_with(&mut h, Vec::new());
    let (fills, ends) = loop_shapes(&shapes);
    let wave = h.app.decks[0].wave_drawn.expect("the zoomed waveform");
    assert!(
        fills.iter().any(|f| wave.contains_rect(*f)),
        "a tint on the zoomed waveform: {fills:?} in {wave:?}"
    );
    assert!(
        fills.iter().any(|f| f.top() >= wave.bottom()),
        "a tint on the overview, under it: {fills:?}"
    );
    for fill in &fills {
        let bracketed = ends
            .iter()
            .filter(|p| {
                p.len() == 4
                    && (fill.left()..=fill.right()).contains(&p[1].x)
                    && (fill.top()..=fill.bottom()).contains(&p[1].y)
            })
            .count();
        assert!(bracketed >= 1, "an end of the loop over {fill:?}");
    }
}
