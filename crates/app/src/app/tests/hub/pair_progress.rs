//! The deck-pair buttons carry their decks' track progress: the top half of
//! a button is its first deck (A or C), the bottom half its second (B or D);
//! in the track end warning's lit phase only that deck's half is danger.

use eframe::egui::{self, Color32, Rect, Shape, vec2};
use fades_engine::{DeckState, EngineState};

use super::Harness;

const SIZE: egui::Vec2 = vec2(100.0, 48.0);

/// A bar fills its half of the button below or above the level meter's strip.
const BAR_HEIGHT: f32 = crate::app::hub::BUTTON_HEIGHT / 2.0 - 4.0;

/// The progress bars of A/B, from the top: for each deck its
/// track and then its fill (the fill is missing when empty), with colours.
fn bars(h: &mut Harness, phone: bool, state: &EngineState) -> Vec<(Rect, Color32)> {
    fn walk(shape: &Shape, out: &mut Vec<(Rect, Color32)>) {
        match shape {
            Shape::Vec(shapes) => shapes.iter().for_each(|s| walk(s, out)),
            Shape::Rect(r) if (r.rect.height() - BAR_HEIGHT).abs() < 0.01 => {
                out.push((r.rect, r.fill));
            }
            _ => {}
        }
    }
    let input = egui::RawInput {
        screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, vec2(400.0, 400.0))),
        ..egui::RawInput::default()
    };
    let app = &mut h.app;
    let mut output = h.ctx.run_ui(input, |ui| {
        app.touch_screen_buttons(ui, state, SIZE, phone);
    });
    output.textures_delta.clear();
    let mut found = Vec::new();
    output
        .shapes
        .iter()
        .for_each(|c| walk(&c.shape, &mut found));
    found.sort_by(|a, b| a.0.top().total_cmp(&b.0.top()));
    found
}

fn deck(position_s: f64, playing: bool) -> DeckState {
    DeckState {
        loaded: true,
        playing,
        duration_s: 200.0,
        position_s,
        ..DeckState::default()
    }
}

#[test]
fn each_half_shows_its_own_deck_and_only_that_half_flashes() {
    let danger = crate::toolkit::palette().danger;
    for (name, phone) in [("pair-progress-phone", true), ("pair-progress-ipad", false)] {
        let mut h = super::tablet(name);
        h.app.settings.deck_count = 4;
        h.app.settings.end_warning_s = 30.0;
        let mut state = EngineState::default();
        // A mid-track, B in a lit tick of the 30 s warning window.
        state.decks[0] = deck(100.0, true);
        state.decks[1] = deck(171.5, true);
        let found = bars(&mut h, phone, &state);
        // A/B: track + fill for each deck (4); C/D: two empty tracks.
        assert_eq!(found.len(), 6, "{name}: {found:?}");
        let (a_track, a_fill, b_track, b_fill) = (found[0], found[1], found[2], found[3]);
        assert!(a_track.0.top() < b_track.0.top(), "{name}: A above B");
        assert!(
            (a_fill.0.width() - a_track.0.width() / 2.0).abs() < 0.01,
            "A at half"
        );
        assert!(b_fill.0.width() > a_fill.0.width(), "B further on");
        assert_ne!(a_track.1, danger, "{name}: A calm");
        assert_ne!(a_fill.1, danger);
        assert_eq!((b_track.1, b_fill.1), (danger, danger), "{name}: B flashes");
        for (_, fill) in &found[4..] {
            assert_ne!(*fill, danger, "{name}: C/D calm");
        }
        // B in the dark tick: calm, and no bar is danger.
        state.decks[1] = deck(172.2, true);
        let found = bars(&mut h, phone, &state);
        assert!(found.iter().all(|b| b.1 != danger), "{name}: dark phase");
    }
}

#[test]
fn an_empty_deck_has_an_empty_track_and_the_bars_stay_inside_the_button() {
    let mut h = super::tablet("pair-progress-empty");
    h.app.settings.deck_count = 2;
    let found = bars(&mut h, false, &EngineState::default());
    assert_eq!(found.len(), 2, "two tracks, no fill: {found:?}");
    assert!(
        found
            .iter()
            .all(|b| b.0.width() > 50.0 && b.0.left() >= 0.0)
    );
    assert!(
        found[0].0.bottom() <= found[1].0.top(),
        "halves do not overlap"
    );
}
