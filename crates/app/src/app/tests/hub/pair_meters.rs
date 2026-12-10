//! The touch hub's deck-pair buttons carry their decks' level meters: the
//! phone's and the iPad's A/B (decks A and B) and C/D (decks C and D); the
//! iPad's A/B/C/D shows all four and has none. The buttons are drawn straight from the column's own
//! function: a Mac window is never a touch device.

use eframe::egui::{self, Rect, Shape, vec2};
use fades_engine::EngineState;

use super::Harness;

const SIZE: egui::Vec2 = vec2(100.0, 40.0);

/// The meter bars (2 points tall) the column's buttons paint when the decks'
/// peaks are `peaks`, from the top: each button's first deck, then its
/// second.
fn column(h: &mut Harness, phone: bool, peaks: [f32; 4]) -> Vec<Rect> {
    fn walk(shape: &Shape, out: &mut Vec<Rect>) {
        match shape {
            Shape::Vec(shapes) => shapes.iter().for_each(|s| walk(s, out)),
            Shape::Rect(r) if (r.rect.height() - 2.0).abs() < 0.01 => out.push(r.rect),
            _ => {}
        }
    }
    let mut state = EngineState::default();
    state.mixer.channel_peaks[..4].copy_from_slice(&peaks);
    let input = egui::RawInput {
        screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, vec2(400.0, 400.0))),
        ..egui::RawInput::default()
    };
    let app = &mut h.app;
    let mut output = h.ctx.run_ui(input, |ui| {
        app.touch_screen_buttons(ui, &state, SIZE, phone);
    });
    output.textures_delta.clear();
    let mut bars = Vec::new();
    output.shapes.iter().for_each(|c| walk(&c.shape, &mut bars));
    bars.sort_by(|a, b| a.top().total_cmp(&b.top()));
    bars
}

fn harness(name: &str, decks: usize) -> Harness {
    let mut h = super::tablet(name);
    h.app.settings.deck_count = decks;
    h
}

#[test]
fn the_ipad_ab_and_cd_buttons_follow_their_own_decks_and_abcd_has_no_meters() {
    let mut h = harness("pair-meters-cd", 4);
    // Bars from the top: [A/B top, A/B foot, C/D top, C/D foot]; the
    // A/B/C/D button has none.
    let ab = column(&mut h, false, [1.0, 1.0, 0.0, 0.0]);
    assert_eq!(ab.len(), 4, "{ab:?}");
    assert!(ab[0].width() > 1.0 && ab[1].width() > 1.0, "A and B on A/B");
    assert!(ab[2].width() < 0.01 && ab[3].width() < 0.01, "not on C/D");
    let cd = column(&mut h, false, [0.0, 0.0, 1.0, 1.0]);
    assert!(cd[0].width() < 0.01 && cd[1].width() < 0.01, "not on A/B");
    assert!(cd[2].width() > 1.0 && cd[3].width() > 1.0, "C and D on C/D");
}

#[test]
fn the_ipad_ab_button_tells_its_decks_apart() {
    let mut h = harness("pair-meters-ab", 4);
    let bars = column(&mut h, false, [1.0, 0.0, 0.0, 0.0]);
    assert!(bars[0].width() > 1.0, "deck A along the top");
    assert!(bars[1].width() < 0.01, "deck B silent along the foot");
    assert!(bars[0].top() < bars[1].top());
}

#[test]
fn with_two_decks_only_the_ab_button_has_meters_and_the_phone_keeps_its_pairs() {
    let mut h = harness("pair-meters-two", 2);
    let bars = column(&mut h, false, [0.5; 4]);
    assert_eq!(bars.len(), 2, "only A/B: {bars:?}");
    for (name, phone) in [("pair-meters-ipad", false), ("pair-meters-phone", true)] {
        let mut p = harness(name, 4);
        let bars = column(&mut p, phone, [0.5; 4]);
        assert_eq!(bars.len(), 4, "A/B and C/D: {bars:?}");
    }
}
